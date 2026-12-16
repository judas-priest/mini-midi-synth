# MIDI Hotplug: ALSA announce-подписка вместо опроса — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Приложение узнаёт о появлении/уходе MIDI-устройств событийно (ALSA sequencer announce-порт, канон Linux), а не опросом раз в секунду; переподхват выбранного порта — мгновенный.

**Architecture:** Фоновая нить подписывается на system announce (client 0, port 1) через крейт `alsa` (уже в дереве через midir — новая зависимость = явная строчка в Cargo.toml, тот же 0.9.x). Каждое CLIENT_START/EXIT/PORT_START/EXIT/PORT_CHANGE → сигнал `mpsc::Channel`. GUI в update() дренирует канал раз в кадр: есть события ИЛИ прошло ≥10 с фолбэк-таймера → `midi_hotplug_check()` (существующая функция: мёртвый порт закрыть, выбранный вернувшийся — реконнект по имени).

**Tech Stack:** Rust, alsa 0.9 (Seq, PortSubscribe, EventType), std::sync::mpsc, egui update loop.

**Ветка:** `fix/footswitch` (входит в PR #120). Референс-реализация канона: a2jmidid, PipeWire a2j, aud_midi («announce-port hotplug»); RtMidi/midir не имеют hotplug-API — подписка на announce единственный событийный путь без своего FFI.

**Best practices, учтённые в дизайне:**
- Подписка ДО первого сканирования (events не теряются; наш собственный ClientStart при создании порта сам даст первичный rescan).
- **Петля самособытий разорвана двумя способами** (review finding #2): (1) `list_ports` переиспользует один глобальный `MidiInput` — больше не создаёт новый ALSA-клиент на каждый опрос, и временные клиенты не broadcast'ят CLIENT_START/EXIT; (2) watcher игнорирует события от СВОЕГО клиента (source client == own).
- Debounce без таймера: пачка announce-событий дренируется в один rescan за кадр.
- Умерший seq-клиент: нить пересоздаёт подписку (sleep 2 с, retry) — подписка живёт вечно.
- Фолбэк-таймер 10 с остаётся предохранителем (если announce-нить не поднялась).
- `tx.send().ok()` — GUI мёртв → процесс умирает вместе с нитью, ошибки игнорируем.
- Гейт `cfg(target_os = "linux")` ВЕЗДЕ (не not-android): alsa не собирается на macOS/Windows (review finding #3); проект поддерживает только Linux+Android.

---

## Test Cases (from the requirement)

Требование: «устройство, выбранное в настройках, переподключается само при разрыве/возврате; реакция мгновенная, без опроса; не выбранные — не трогаем». Юнит-тестов на OS-события нет (аналог audio hotplug #18 — ручная приёмка). Матрица ручных проверок = Task 4.

## Negative Matrix

- ❌ ~~missing field~~ — не применимо: конфигурационных полей нет, канал Option.
- ❌ ~~null~~ — не применимо: Rust.
- ✅ **zero/empty** — ни одного выбранного порта (config.midi.port_names пуст): rescan должен быть no-op без ошибок и тостов. Проверка Task 4-3.
- ✅ **duplicate/concurrent** — пачка announce-событий (client+port+subs на один девайс) → ровно один rescan за кадр, без дублей тостов. Проверка Task 4-2.
- ✅ **external-call failure** — Seq::open упал (нет /dev/snd/seq): нить молча ретраит каждые 2 с, GUI не падает, фолбэк-таймер работает. Проверка Task 4-4.
- ✅ **idle stability** — приложение простаивает 2 мин с подключённым девайсом: ни rescan-ов, ни тостов, ни client-churn (проверка Task 4-5, защита от петли self-events).
- ❌ ~~clock skew~~ — не применимо: независимых часов нет (один Instant в GUI).

---

### Task 1: alsa-зависимость + announce-watcher нить

**Files:**
- Modify: `Cargo.toml` (target-зависимости)
- Modify: `src/midi.rs` (pub-функция watcher + правка list_ports)

- [ ] **Step 1: Добавить alsa в Cargo.toml**

Секция `[target.'cfg(target_os = "linux")'.dependencies]` УЖЕ ЕСТЬ (Cargo.toml:54-57, «Desktop-only»: cpal+libc) — добавить строчку В НЕЁ:

```toml
alsa = "0.9"
```

anchor-checked: 2026-12-15

Версия совпадёт с transitive (midir → alsa 0.9.1) — Cargo.lock переиспользует тот же пакет, новый код в lock-файле не появится.

- [ ] **Step 2: watcher-нить в src/midi.rs**

Добавить в конец `src/midi.rs`:

```rust
/// Нить-подписчик ALSA announce (client 0, port 1): ядро шлёт события при
/// появлении/уходе ЛЮБОГО sequencer-клиента (USB-MIDI, BT-MIDI от bluetoothd,
/// виртуальные порты). Каждое событие hotplug → сигнал в GUI-канал.
/// Канон вместо опроса list_ports (a2jmidid, PipeWire a2j так же).
/// Петля самособытий: события от СВОЕГО клиента игнорируются (source ==
/// own client). Умерший seq-клиент: пересоздать подписку (2 с backoff).
/// GUI-канал умер (приложение закрывается) — send игнорируется.
#[cfg(target_os = "linux")]
pub fn spawn_announce_watcher(tx: std::sync::mpsc::Sender<()>) {
    use alsa::{Direction, PortCap, PortType, Seq, seq};

    std::thread::Builder::new()
        .name("midi-announce".into())
        .spawn(move || loop {
            let seq = Seq::open(None, Some(Direction::Capture), false).and_then(|seq| {
                let client = seq.client_id()?;
                let port = seq.create_simple_port(
                    std::ffi::CStr::from_bytes_with_nul(b"mini_midi_synth announce\0").unwrap(),
                    PortCap::WRITE | PortCap::SUBS_WRITE,
                    PortType::MIDI_GENERIC,
                )?;
                let subs = seq::PortSubscribe::empty()?;
                subs.set_sender(seq::Addr::system_announce());
                subs.set_dest(seq::Addr { client, port });
                seq.subscribe_port(&subs)?;
                Ok((seq, client))
            });
            let (seq, own_client) = match seq {
                Ok(pair) => pair,
                Err(_) => {
                    // Нет /dev/snd/seq и т.п.: GUI живёт на фолбэк-таймере.
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    continue;
                }
            };
            loop {
                match seq.input().event_input() {
                    Ok(ev) => {
                        use alsa::seq::EventType::*;
                        // Фильтр самособытий: клиент события в ДАННЫХ
                        // (data.addr), не в source — source announce-событий
                        // всегда (0, 1).
                        if let Some(a) = ev.get_data::<seq::Addr>() {
                            if a.client == own_client { continue; }
                        }
                        if matches!(
                            ev.get_type(),
                            ClientStart | ClientChange | ClientExit
                                | PortStart | PortExit | PortChange
                        ) {
                            tx.send(()).ok();
                        }
                    }
                    Err(_) => break, // секвенсор умер — пересоздать подписку
                }
            }
        })
        .ok();
}
```

- [ ] **Step 3: list_ports без client-churn**

Текущий `list_ports` создаёт `MidiInput::new("mini_midi_synth_list")` на каждый вызов — это новый ALSA-клиент + broadcast CLIENT_START/CLIENT_EXIT каждое опроса = петля rescan. Заменить тело на переиспользование одного клиента:

```rust
pub fn list_ports() -> Result<Vec<String>> {
    // Один клиент на процесс: MidiInput::new регистрирует ALSA-клиент, и
    // temp-клиент на каждый вызов broadcast'ит announce-события (петля для
    // announce-подписчика). MidiInput: !Sync (alsa Seq содержит Cell) —
    // поэтому Mutex; poisoned → данные живы (только enumeration), берем.
    static LIST_IN: std::sync::OnceLock<std::sync::Mutex<MidiInput>> =
        std::sync::OnceLock::new();
    let midi_in = LIST_IN.get_or_init(|| {
        Mutex::new(MidiInput::new("mini_midi_synth_list").expect("MidiInput::new failed"))
    });
    let midi_in = midi_in.lock().unwrap_or_else(|e| e.into_inner());
    let ports = midi_in.ports();
    let names: Vec<String> = ports
        .iter()
        .filter_map(|p| midi_in.port_name(p).ok())
        .collect();
    Ok(names)
}
```

(Сигнатура и `Result<Vec<String>>` не меняются. Замечание (round-3 #6): ошибка `MidiInput::new` раньше шла через `?` в Result, теперь `expect` → паника без ALSA-подсистемы. Осознанно: в старом коде каждый вызов падал бы там же; на Linux+Android (единственные цели проекта) ALSA-подсистема есть всегда. `Mutex` уже в scope `src/midi.rs:10`. Thread_local НЕ годится: list_ports зовут 3 потока — TLS дал бы по клиенту на поток, тот же churn.)

- [ ] **Step 4: Компиляция**

Run: `cargo clippy --all-targets -- -D warnings`
Expected: чисто, 0 warnings.

### Task 2: канал в App + событийный rescan в update()

**Files:**
- Modify: `src/gui/app_structs.rs:193` (SettingsAudioUi)
- Modify: `src/gui/mod.rs:325-331` (App::new сигнатура), `src/gui/mod.rs:~380` (инициализация), `src/gui/mod.rs` update() (блок MIDI hotplug)
- Modify: `src/gui/settings.rs` (убрать старый 1 с-таймер — заменяется)

- [ ] **Step 1: поле канала в SettingsAudioUi**

`src/gui/app_structs.rs`, после `pub midi_poll_last: Option<std::time::Instant>,`:

```rust
    /// MIDI hotplug: announce-нить (alsa) пулит сюда при событиях ядра.
    pub midi_hotplug_rx: Option<std::sync::mpsc::Receiver<()>>,
```

- [ ] **Step 2: параметр App::new**

`src/gui/mod.rs`, сигнатура `App::new` — добавить последним параметром:

```rust
    pub(crate) fn new(
        c: crate::init::CommonInit,
        on_midi_reconnect: MidiReconnectFn,
        on_midi_drop_port: MidiDropPortFn,
        layer_a: PartState,
        layer_b: PartState,
        parts_extra: Vec<PartState>,
        midi_hotplug_rx: Option<std::sync::mpsc::Receiver<()>>,
    ) -> Self {
```

Инициализация в `settings_audio_ui: SettingsAudioUi { ... }`:

```rust
                midi_poll_last: None,
                midi_hotplug_rx,
```

- [ ] **Step 3: update() — канал вместо 1 с-таймера**

В `update()` заменить существующий блок:

```rust
        // MIDI hotplug (BT-футсвич): линк рвётся на секунду — ALSA-порт
        // исчезает и коннект midir умирает; BlueZ восстанавливает линк, но
        // приложение молча теряет кнопки. Раз в секунду: пропавший порт =
        // закрыть мёртвый коннект; вернувшийся ВЫБРАННЫЙ = реконнект по
        // имени. GUI-поток, аудио не затронуто.
        #[cfg(not(target_os = "android"))]
        if self.settings_audio_ui.midi_poll_last.map(|t| now.duration_since(t) >= Duration::from_secs(1)).unwrap_or(true) {
            self.settings_audio_ui.midi_poll_last = Some(now);
            self.midi_hotplug_check();
        }
```

на:

```rust
        // MIDI hotplug: событийно. Announce-нить (midi.rs) шлёт сигнал на
        // каждое CLIENT/PORT событие ядра; пачка событий = один rescan за
        // кадр. Фолбэк 10 с — если announce-нить не поднялась (нет /dev/snd).
        // Пропавший порт = закрыть мёртвый коннект; вернувшийся ВЫБРАННЫЙ =
        // реконнект по имени. GUI-поток, аудио не затронуто.
        #[cfg(target_os = "linux")]
        {
            let mut hotplug = false;
            if let Some(rx) = &self.settings_audio_ui.midi_hotplug_rx {
                while rx.try_recv().is_ok() { hotplug = true; }
            }
            let fallback_due = self.settings_audio_ui.midi_poll_last
                .map(|t| now.duration_since(t) >= Duration::from_secs(10))
                .unwrap_or(true);
            if hotplug || fallback_due {
                self.settings_audio_ui.midi_poll_last = Some(now);
                self.midi_hotplug_check();
            }
        }
```

Комментарии обновить: в `src/gui/settings.rs` над `midi_hotplug_check` — строку «раз в секунду» заменить на «при announce-событиях ядра + фолбэк раз в 10 с из update»; в `src/gui/app_structs.rs` doc-комментарий `midi_poll_last` — на «время последнего rescan (фолбэк announce-нити, 10 с)».

### Task 3: проводка в lib.rs

**Files:**
- Modify: `src/lib.rs` (run_gui, перед App::new; единственный call site)

- [ ] **Step 1: создать канал, поднять нить, передать в App::new**

Непосредственно перед `let mut app = gui::App::new(...)`:

```rust
    // MIDI hotplug: announce-нить ядра → GUI-канал (linux; на Android AMidi
    // и порт-списка нет — канал None, update() живёт на пустой ветке).
    #[cfg(target_os = "linux")]
    let midi_hotplug_rx = {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        midi::spawn_announce_watcher(tx);
        Some(rx)
    };
    #[cfg(not(target_os = "linux"))]
    let midi_hotplug_rx: Option<std::sync::mpsc::Receiver<()>> = None;

    let mut app = gui::App::new(c, on_midi_reconnect, on_midi_drop_port, layer_a, layer_b, parts_extra, midi_hotplug_rx);
```

(`Some(rx)` обязателен — параметр `Option<Receiver<()>>`, bare `Receiver` не коэрсится; review finding #1.)

- [ ] **Step 2: полные гейты**

Run: `cargo clippy --all-targets -- -D warnings && cargo test && cargo test --features rt-assert --test rt_safety`
Expected: 0 warnings, все тесты зелёные (goldens byte-identical — аудио-путь не тронут).

- [ ] **Step 3: Commit**

```bash
git add Cargo.toml Cargo.lock src/midi.rs src/gui/mod.rs src/gui/settings.rs src/gui/app_structs.rs src/lib.rs
git commit -m "feat: MIDI hotplug via ALSA announce subscription — event-driven, no polling"
```

### Task 4: ручная приёмка (юзер/агент, приложение запущено)

- [ ] **Step 1: recan при возврате девайса** — `bluetoothctl disconnect 4C:09:6B:39:D4:D2`, подождать 3 с, `bluetoothctl connect 4C:09:6B:39:D4:D2`. Ожидание: тост «MIDI: FootCtrlPlus» ≤ 1 с после connect, кнопки футсвича шлют события (aseqdump параллельно или проверка в приложении).
- [ ] **Step 2: debounce пачки** — при connect каждого девайса announce шлёт 3+ событий; ожидание: ровно ОДИН тост на девайс за кадр, без дубликатов.
- [ ] **Step 3: пустой конфиг** — убрать оба порта в Settings (dropdown → none), переключить BT. Ожидание: никаких тостов/ошибок, приложение живо.
- [ ] **Step 4: устойчивость нити** — выключить BT адаптер (`rfkill block bluetooth`) на 5 с, включить. Ожидание: фолбэк-tаймер держит rescan (порт «исчез» → коннект закрыт; вернулся → реконнект); announce-нить молча жива после rfkill unblock (Seq-клиент выживает rfkill; при смерти — сам восстанавливается).
- [ ] **Step 5: idle stability (анти-петля)** — оставить приложение в покое на 2 минуты с подключённым девайсом и с ЭКРАНОМ SETTINGS ОТКРЫТЫМ (dropdown'ы дёргают apply_midi_changes). Ожидание: ни одного лишнего тоста «MIDI: …». Доказательство отсутствия петли: `aseqdump -l | grep mini_midi_synth` — число клиентов СТАБИЛЬНО НЕ РАСТЁТ (норма: list-клиент + announce-клиент + один mini_midi_synth_in на живой коннект).
- [ ] **Step 6: push** — `git push origin fix/footswitch` (PR #120 обновится).

---

## Self-review

- Spec coverage: «событийно вместо опроса» — Tasks 1-3; «мгновенный переподхват» — Task 4-1; «не хардкод, только выбранные» — уже в midi_hotplug_check (config.midi.port_names), приёмка Task 4-3. Gap: нет.
- Placeholders: нет — весь код в задачах.
- Типы: `Sender<()>`/`Receiver<()>` согласованы между midi.rs (Task 1), App::new (Task 2), lib.rs (Task 3, Some(rx)). ✔
- Round-1 findings #1-#6 — исправлены. Round-2 findings: #1 OnceLock<Mutex<MidiInput>> (MidiInput: !Sync), #2 фильтр самособытий по data.addr (get_data::<Addr>()), #3 seq без mut, #4 ClientChange добавлен, #5 метрика idle-приёмки («число клиентов не растёт»), #6 — ПРИНЯТ как известный паттерн (midi_poll_last уже read-dead на Android сегодня; гейтовать поле не будем — не регрессия, не блокер). Исправлено в тексте. ✔


# FootCtrlPlus: мультипорт + CC 80-83 действия + естественный mute Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

anchor-checked: 2026-12-04 (HEAD 6efef6b-линия master после мержей #108-#118;
спека: docs/superpowers/specs/2026-12-04-footswitch.md; якоря: init.rs
243-264 midi-коннект, settings.rs 251+/968 rebuild, mod.rs CC-хендлер ~1176-1248
post-QW3, events.rs:122 SetPartTranspose, part.rs transpose i8 −24..24)

**Goal:** FootCtrlPlus (4 кнопки, CC 80-83 по факту дампa) управляет синтом:
REC/стоп лупера, tap tempo, octave −/+; приложение слушает SMK-37 и футсвич
ОДНОВРЕМЕННО; кнопка C+D-комбо (CC 84) — mute активного парта с естественным
затуханием.

**Architecture:** (1) мультипорт — config.midi.port_name → port_names: Vec
(serde-default миграция), midi_conn: один → Vec<MidiInputConnection> с клоном
общего midi_tx на каждый порт; Settings — чекбокс-список портов вместо
dropdown; (2) CC-перехват 80-84 в handle_event ДО cc_map (value ≥ 64 =
действие, release проглатывается целиком); (3) tap tempo по счётчику
`samples_played: u64` в tick_block (RT-детерминированно, тест без слипов);
(4) mute через существующий SetPartMute, чья семантика меняется на
«естественный релиз»: mute → голоса парта получают note_off (свои release-
огибающие) + флаг гейтит новые ноты до unmute; mute_gain-ramp больше не нужен
для этого пути.

**Tech Stack:** Rust; тесты: src/synth/tests.rs (SynthEngine + handle_event),
tests/master_rec_sync.rs harness для REC.

**Проверенные факты (master после #119-мержа; имена — locate by name):**
- init.rs:243-264: single port_name → find_midi_port → midi::connect(idx,
  midi_tx_shared.clone(), note_state, pad_state) → midi_conn: Option<...>;
  midi_tx_shared: rtrb Producer (клонируется — существующий connect уже берёт
  clone).
- settings.rs:251+: rebuild-путь (смена порта → новый ring + re-коннект),
  968+: использование selected_midi_port; settings_audio_ui.selected_midi_port:
  String (dropdown 780-782).
- midi::connect (src/midi.rs) — подключение по индексу, callback пушит в tx.
- mod.rs CC-хендлер (QW3 Task 6): panic 120/123 → ch9-гвард → breath/expr →
  sustain → cc_map + CcReceived; bare `return;` валиден (panic-arm);
  handle_event возвращает (), зовётся на RT-потоке (audio.rs:197/264 drain).
- Instant::now() на RT — прецедент audio.rs:184 (vDSO-комментарий); для
  детерминизма тестов выбран счётчик samples в tick_block.
- events.rs:122 SetPartTranspose { part, semitones } — handler ABSOLUTE
  (mod.rs:1631: l.transpose = semitones); Part.transpose: i8; GUI-канон
  −24..=24 (layers.rs:572); звучащие ноты не re-key'ятся (transpose на
  dispatch, part.rs:270/517).
- BPM SSOT: drum_engine.sequencer.bpm (BPM-слайдер через ControlEvent::
  DrumSeqBpm, mod.rs:1722); set_bpm на LFO/Arp — наследуют оттуда per-block.
- SetPartMute { part, mute } существует; mute_gain ramp 5 мс в tick_block
  (~2489-2500).
- active_part: Arc<AtomicU8> (mod.rs:275) — читать .load(Relaxed).
- handle_control зовётся из handle_event на RT — БЕЗ Instant/alloc;
  rt_safety тест: tests/rt_safety.rs:22 handle_event под гвардом.

---

## Test Cases (from the requirement)

- TC1 (мультипорт): два порта подключены (фикстура: два test-порта midir или
  unit на уровне конфигурации) → события из ОБЕИХ连线 в один ring. Если midir
  в тестах не даёт два виртуальных порта — unit: конфиг с двумя именами →
  Vec<connection> длины 2 (mock-индексы), события — код-ревью + экран.
- TC2 (CC80): CC80 v127 → master_rec_atom ≠ idle (armed/Recording); CC80
  ещё раз (после tick-шагов через boundary для quantized close) → capture
  закрыт. Хрнarness tests/master_rec_sync.rs (CC-события через handle_event —
  прецедент CC64).
- TC3 (tap): CC81 v127 в t=0 и t=0.5 c (по samples_played-сдвигу — тест
  инжектит тики) → sequencer.bpm ≈ 120.
- TC4 (octave): CC82 → parts[active].transpose == −12; CC83 → 0; clamp:
  CC82 при −24 → остаётся −24.
- TC5 (release-гейт): CC82 v0 (release) → ничего; CC79/CC84 → в cc_map
  (не перехвачены, кроме CC84-mute в Task 4).
- TC6 (natural mute): CC84 → part.mute on + голоса в release (не мгновенный
  silence: is_releasing допустим); CC84 снова → unmute, новые ноты звучат;
  pedal-held нота на mute → затухает естественно (release), не click.
- Негатив: ч9 CC80 — гвард ch9 раньше перехвата (drum-канал не управляет);
  unknown cc — cc_map как раньше; config без port_names (старый port_name) —
  миграция serde: port_name → port_names = [name] (serde default + custom
  deserialize или отдельное поле с миграцией в deserialize_with).
- ~~~timeout~~ — n/a; ~~~clock-skew~~ — tap по одному счётчику, n/a.

---

### Task 1: мультипорт MIDI-входа

**Files:** Modify `src/config.rs` (midi.port_name → port_names: Vec<String>,
serde-миграция: старый port_name читается → port_names=[name] через
deserialize_with или #[serde(alias)]... точный механизм: поле
`port_names: Vec<String>` с `#[serde(default, deserialize_with =
"migrate_port_name")]`, миграция читает старое поле port_name), `src/init.rs`
(243-264: коннект КАЖДОГО имени из port_names → Vec<MidiInputConnection>,
midi_tx_shared.clone() на каждый), `src/gui/settings.rs` (rebuild-путь 251+:
переподключение всех выбранных; UI 773-790: dropdown → чекбокс-список
портов), `src/gui/app_structs.rs`/settings_audio (selected_midi_port: String →
ports_selected: Vec<String>).

- [ ] Step 1: config.rs — миграция старого конфига:
```rust
/// Выбранные MIDI-входы (мультипорт: SMK-37 + футсвич одновременно).
/// Миграция: старый port_name → [port_name].
#[serde(default, deserialize_with = "de_port_names")]
pub port_names: Vec<String>,
```
  (реализатор: старое поле port_name оставить с #[serde(default)] для
  обратной читаемости или удалить + deserialize_with читает оба варианта —
  выбрать минимальный чистый механизм; тест: старый JSON → port_names = [старое
  имя]; новый JSON с port_names → как есть.)
- [ ] Step 2: init.rs — цикл коннекта по всем именам:
```rust
    let mut midi_conns = Vec::new();
    for name in &config.midi.port_names {
        if let Some(idx) = find_midi_port(&midi_port_names, name) {
            if let Ok(c) = midi::connect(idx, midi_tx_shared.clone(), note_state.clone(), pad_state.clone()) {
                midi_conns.push(c);
            }
        }
    }
```
  (fallback «Some(0)» старого кода — только если port_names пуст и порт 0
  существует; сохранить поведение «ничего не выбрано = нет коннекта».)
- [ ] Step 3: settings.rs rebuild-путь — то же циклическое подключение всех
  ports_selected; GUI: чекбокс-список всех midi_port_names, галочка =
  порт в ports_selected; изменение галочки → rebuild (как сейчас смена
  dropdown).
- [ ] Step 4: CommonInit поля: midi_conn: Option → midi_conns: Vec<...>;
  midi_connected_name → midi_connected_names: Vec<String> (header-строка
  «MIDI: …» — склеить имена через « + »); все потребители по компилятору.
- [ ] Step 5: gates: clippy; cargo test; rt_safety; golden_fx; экран: SMK-37
  и FootCtrlPlus подключены одновременно, ноты с клавиатуры работают.
- [ ] Step 6: коммит `feat: multi-port MIDI input — listen to all selected ports (footswitch + keyboard)`.

### Task 2: перехват CC 80-83 + octave

**Files:** Modify `src/synth/mod.rs` (CC-хендлер).

- [ ] Step 1: failing-тесты (src/synth/tests.rs, SynthEngine harness):
  CC80 → rec armed; CC81×2 → bpm; CC82 → transpose −12; CC83 → 0; CC82 v0 →
  no-op; CC79/CC84 → в cc_map (не перехвачены на этом этапе).
- [ ] Step 2: в CC-хендлере после ch9-гварда, ДО breath/expression:
```rust
                // FootCtrlPlus (юзер 2026-12-04): CC 80-83 — действия ногой.
                // Перехват ДО cc_map/learn. Press (value>=64) триггерит,
                // release проглатывается целиком (в cc_map тоже — иначе
                // learn поймает release).
                if matches!(cc, 80..=83) {
                    if value >= 64 {
                        match cc {
                            80 => self.master_toggle_record(),
                            82 | 83 => {
                                let part = self.active_part.load(Ordering::Relaxed) as usize;
                                let cur = self.parts[part].transpose as i16;
                                let next = (cur + if cc == 82 { -12 } else { 12 }).clamp(-24, 24) as i8;
                                self.handle_control(ControlEvent::SetPartTranspose { part, semitones: next });
                            }
                            _ => {}
                        }
                    }
                    return;
                }
```
  (master_toggle_record напрямую — прецедент set_sustain/drain_notes на
  MIDI-путях; handle_control рекурсивный вызов валиден — тот же поток/контракт;
  transpose ABSOLUTE (mod.rs:1631) → считаем next от текущего; clamp ±24 —
  GUI-канон (review #4).)
- [ ] Step 3: gates: clippy; cargo test; rt_safety; golden_fx.
- [ ] Step 4: коммит `feat: FootCtrlPlus CC 80-83 — looper rec, octave shift on active part (user decision 2026-12-04)`.

### Task 3: действия через config (не хардкод)

**Files:** Modify `src/config.rs` (ui.footswitch_actions: [String; 4]),
`src/gui/app_structs.rs`/`src/gui/settings.rs` (секция Footswitch: 4 dropdown),
`src/synth/mod.rs` (lookup).

- [ ] Step 1: config.rs (в ui-секцию):
```rust
    /// Действия кнопок футсвича (CC 80-83). Список действий — константа
    /// FOOTSWITCH_ACTIONS в synth/mod.rs. Меняется в Settings, переживает
    /// рестарт (канон keybinds).
    #[serde(default = "default_footswitch_actions")]
    pub footswitch_actions: [String; 4],
```
  default = ["looper_rec", "tap_tempo", "octave_down", "octave_up"].
- [ ] Step 2: synth/mod.rs — константа действий + lookup в перехвате Task 2:
```rust
pub const FOOTSWITCH_ACTIONS: &[&str] = &[
    "looper_rec", "tap_tempo", "octave_down", "octave_up",
    "mute_toggle", "panic", "preset_next", "preset_prev",
];
```
  CC80-83 → action = config.footswitch_actions[cc-80] → dispatch по строке
  (match). НОВЫЕ действия mute_toggle/panic/preset_* реализуются в этом же
  match (panic = все ноты off существующим путём; preset ± — существующий
  пресет-свитч путь).
- [ ] Step 3: Settings UI (settings.rs, секция Footswitch): 4 dropdown'а
  (FOOTSWITCH_ACTIONS) ↔ config.ui.footswitch_actions, сохранение
  mark_config_dirty (канон Settings).
- [ ] Step 4: gates + коммит `feat: footswitch actions — config-driven, Settings dropdowns (user decision 2026-12-04)`.

### Task 4: CC84 — natural mute активного парта

**Files:** Modify `src/synth/mod.rs` (CC84 в перехвате + хендлер), `src/synth/
part.rs`/drum-gain путь (mute → natural release), тесты.

- [ ] Step 1: failing-тест: CC84 → part.mute on + активные голоса в release
  (is_releasing, не мгновенный silence); новые ноты при mute НЕ звучат;
  CC84 снова → новые ноты звучат; pedal-held нота при mute → natural decay
  (не click).
- [ ] Step 2: семантика (поведение СУЩЕСТВУЮЩЕГО mute меняется на natural —
  задокументировать; looper layer-mutes и консольные мьюты получают тот же
  natural decay = улучшение):
```rust
        // SetPartMute handler: mute = естественный релиз (канон демпфера:
        // пиано 100-300 мс, пэды дольше — свои release-огибающие), плюс
        // флаг-гейт новых нот до unmute. Anti-click не нужен: release-
        // огибающие гладки по определению.
        if mute {
            for v in &mut part.voices {
                if v.active && !v.is_releasing() { v.note_off(); }
            }
        }
        part.muted = mute; // гейт новых нот (как сейчас)
```
  (существующий mute_gain ramp 5 мс остаётся для unmute-появления и путей,
  где мгновенная тишина нужна; mute_gain-путь НЕ удалять — сузить скоуп:
  natural release — ТОЛЬКО на ножевом mute-toggle, существующий GUI/console
  mute не меняется в этом таске... РЕШЕНИЕ: если реализация общего пути проще
  — менять общий, но behavior change задокументировать в коммите.)
- [ ] Step 3: CC84 в перехвате Task 2 (расширить match: `84 => toggle mute
  active part`) — ТУПО нажатие C+D комбо шлёт CC84 once (проверить дампом
  после настройки комбо в приложении: если комбо шлёт press+release — гейт
  value>=64 уже отсекает release).
- [ ] Step 4: gates + коммит `feat: CC84 — natural mute of active part (footswitch combo C+D)`.

### Task 5: tap tempo

**Files:** Modify `src/synth/mod.rs` (поле samples_played: u64 в tick_block +
поля tap_last/tap_prev: u64, tap_armed: bool; footswitch_tap_tempo()), тест.

- [ ] Step 1: failing-тест: два CC81 с шагом тиков = 0.5 c (24000×...) →
  sequencer.bpm ≈ 120; интервал 1.0 c → ≈ 60; интервал 5 c → сброс серии
  (bpm не меняется).
- [ ] Step 2: реализация: tick_block: `self.samples_played =
  self.samples_played.wrapping_add(buf.len() as u64);` (одно место, рядом с
  mute_gain); CC81 → footswitch_tap_tempo():
```rust
    /// Tap tempo футсвичом: интервал двух последних тапов → BPM (юзер
    /// 2026-12-04). Вне [0.2, 2.0] c — сброс серии (мимо ритма).
    fn footswitch_tap_tempo(&mut self) {
        let now = self.samples_played;
        let prev = self.tap_last;
        self.tap_last = now;
        if self.tap_armed {
            let interval_samples = now.saturating_sub(prev);
            let sec = interval_samples as f32 / self.sample_rate;
            if (0.2..=2.0).contains(&sec) {
                let bpm = 60.0 / sec;
                self.drum_engine.sequencer.bpm = bpm; // SSOT, как BPM-слайдер
                // TODO(GUI): BPM-поле отстает до следующего касания (нет
                // фидбека) — accepted, задокументировано в спеке F3.
            } else {
                self.tap_armed = false; // серия сброшена
            }
        } else {
            self.tap_armed = true;
        }
    }
```
  (первый тап — arm; GUI-поле BPM синхронизируется только следующим касанием
  слайдера — accepted, в спеке F3.)
- [ ] Step 3: gates + коммит `feat: tap tempo on footswitch CC81 — interval of last two taps (user decision 2026-12-04)`.

### Task 6: Верификация

- [ ] Step 1: полный гейт: clippy / cargo test / rt_safety / deny / goldens.
- [ ] Step 2: PR → squash → rebuild → launch → ЭКРАН (юзер): кнопки ногой —
  REC, темп, октавы; C+D — mute с естественным затуханием; SMK-37 играет
  одновременно; настройка портов в Settings чекбоксами.

## Out of scope
- «Learn»-режим назначения (CC фиксированы 80-84 перепрошивкой).
- Банки E/F (A+B/C+D заняты: octave-pair заняты C и D по отдельности;
  комбо C+D = mute; A+B свободно — вернёмся, если действий станет > 8).
- GUI-фидбек BPM/transpose (отстают до касания — accepted).
- Сустейн-роли педали, #28 (сустейн-лупер) — отдельно.

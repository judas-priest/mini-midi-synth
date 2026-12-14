# FootCtrlPlus: мультипорт + CC 80-83 действия + fs-mute (natural release) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

status: draft v2 (round-1 ревью учтено: RT-безопасный экшен-lookup через
ControlEvent, Vec-слот reconnect'а, fs-mute как ОТДЕЛЬНЫЙ флаг вне
mute/mute_gain-архитектуры, action-каталог согласован со спекой)
anchor-checked: 2026-12-04 (якоря по именам; HEAD = master a537a32+)

**Goal:** FootCtrlPlus (4 кнопки, CC 80-83 press=127/release=0, канал 1,
подтверждено aseqdump) + комбо C+D (CC 84, настроить в приложении) управляют
синтом; приложение слушает SMK-37 и футсвич ОДНОВРЕМЕННО; назначения — из
Settings, переживают рестарт; mute = естественное затухание.

**Architecture:**
- **Экшен-lookup: RT-безопасно.** CC-хендлер живёт на аудио-потоке (handle_event
  → drain midi_rx), Config/App — на GUI-потоке: читать config оттуда НЕЛЬЗЯ
  (review C1). Синт держит СВОЮ копию `[FsAction; 4]` (u8-идентификаторы),
  обновляемую новым `ControlEvent::SetFootswitchActions([u8; 4])` (Copy,
  через rtrb — без аллокаций; GUI шлёт при смене в Settings + при init).
  Дефолт = [Rec, TapTempo, OctDown, OctUp].
- **Мультипорт:** `config.midi.port_name: Option<String>` → `port_names:
  Vec<String>` (serde-миграция, Option → Vec); lib.rs `midi_handle:
  Arc<Mutex<Option<Connection>>>` (ОДИН слот — повторное apply замыкает
  старый коннект, review C2) → слот-карта по имени порта; settings.rs
  apply_midi — diff add/remove по чекбоксам; headless.rs — использует
  port_names[0] (первый выбранный) — задокументировать.
- **fs-mute — ОТДЕЛЬНЫЙ флаг**, НЕ через SetPartMute/mute/mute_gain: (а)
  `part.mute` гонит mute_gain 5ms-микс в 0 → natural release неслышен;
  (б) SetPartMute зовётся GUI-кнопкой, preset-restore и SetPartFull —
  менять его семантику = blast radius на всё (review C3/C4). fs_mute: on →
  drain_notes (kill=false, DSP-голоса в release-огибающие) + part_all_notes_off
  (SF2-release) один раз; route_note_on гейтит новые ноты пока fs_mute;
  off → гейт открыт. GUI/console мьюты не задеты вообще.
- **Tap tempo время:** `samples_played: u64` копится в tick_block (RT,
  детерминизм теста); Instant на RT — прецедент есть (audio.rs:184), но
  счётчик позволяет тест без слипов.
- **CC-перехват:** value 127/0 = press/release; действие ТОЛЬКО на press;
  press И release проглатываются целиком (не доходят до cc_map/learn);
  после ch9-гварда, ДО breath/expression и CC1-4 (CC80-83 как mod-источники
  отключены — намеренно, коммент).

**Tech Stack:** Rust; тесты: src/synth/tests.rs + tests/master_rec_sync.rs
(CC-события через handle_event — прецедент CC64; tick-шаги для времени).

**Проверенные факты (ревью round-1, HEAD master):**
- handle_event на RT (audio.rs:197/264 drain midi_rx в cpal-callback);
  handle_event возвращает (); bare return валиден (panic-arm mod.rs:1207);
  handle_control #[must_use] → `let _ = self.handle_control(..)`.
- MIDI-хендлеры зовут engine fns напрямую (set_sustain/drain_notes,
  mod.rs:1184-1206) — прецедент для master_toggle_record().
- CC-хендлер: panic 120/123 (1180-1208) → ch9-гвард (1214) → CC1-4 (1216-1220)
  → breath/expr (1221-1232) → sustain (1233+) → cc_map+CcReceived (1236+).
- active_part: Arc<AtomicU8> (mod.rs:275) — .load(Relaxed).
- SetPartTranspose ABSOLUTE (mod.rs:1631: l.transpose = semitones);
  Part.transpose: i8; GUI-канон −24..=24 (layers.rs:572); transpose на
  dispatch — звучащие не re-key'ятся (part.rs:270/517); mid-note transpose
  не вешает голоса (DSP release по src_note, part.rs:561/575).
- SetPartMute (mod.rs:1529-1550): mute → drain_notes(kill=false) [DSP уже
  natural] + sampler.set_layer_volume(part, 0.0) [SF2 tails kill INSTANTLY];
  mute_gain 5ms mix (2433-2438); SetPartVolume держит SF2-гейт при l.mute
  (1605). Потребители SetPartMute: GUI-кнопка (layers.rs:464), preset-restore
  (gui/mod.rs:1641/2029/2306), SetPartFull (mod.rs:1454) — blast radius
  поэтому fs-mute отдельным флагом.
- master_toggle_record() (mod.rs:779): quantized arm → Recording на boundary;
  повтор → finish_pending → close на следующем boundary (mod.rs:786-790);
  тест-харнесс шагает тиками через boundary (master_rec_sync.rs:35-60).
- midi_tx_shared: SharedMidiTx = Arc<Mutex<Producer<MidiEvent>>> (midi.rs:61);
  midi::connect принимает его; два колбэка → contention на Mutex = короткий
  blocking lock (НЕ дроп; дроп только при заполнении ринга — считается) —
  приемлемо, коммент в Task 1 Step 2/3 (review round-2 #6).
- lib.rs:146-159: midi_handle Arc<Mutex<Option<MidiInputConnection<()>>>> —
  ОДИН слот; on_midi_reconnect(port_name) заменяет соединение;
  settings.rs apply_midi (967-987) зовёт замыкание per port.
- headless.rs:118/141/211: свой midi_conn/current_midi_port/config.midi.port_name
  loop — Vec-ификация задевает: решение — headless использует port_names[0].
- config.midi.port_name: Option<String> (config.rs:107); settings_audio_ui.
  selected_midi_port: Option<String> (app_structs.rs:190).
- rtrb Producer: SharedMidiTx уже Arc<Mutex> — новый порт = ещё один clone
  Arc (не Producer::clone).
- has_active_notes part.rs:596, mseg release 580-583 — route_note_off хвосты
  (не задеты).

---

## Test Cases (from the requirement)

- TC1 (мультипорт): port_names = [SMK, Foot] → ОБА порта коннектятся
  (Vec длины 2); событие из Foot-порта доходит до midi-ринга.
- TC2 (CC80 REC): CC80 press → capture armed/Recording; CC80 press (после
  tick-шагов через boundary — quantized close, harness master_rec_sync:35-60)
  → закрыт; CC80 release (v0) → no-op.
- TC3 (tap, review #2 — арифметика): CC81 в t, t+0.5 c → bpm ≈ 120
  (интервал 0.5); ТРЕТИЙ тап в t+1.5 c (интервал 1.0 от второго) → bpm ≈ 60;
  CC81 через 5 c → серия сброшена, bpm не изменился. Интервал квантуется
  блоком (BLOCK_SIZE) — допуск ±1 блок.
- TC4 (octave): CC82 → transpose активного парта −12; CC83 → 0; CC82 при
  −24 → остаётся −24; release (v0) → no-op.
- TC5 (fs-mute): CC84 press → fs_mute on: активные голоса в release
  (is_releasing — natural decay), новые ноты парта НЕ звучат; CC84 press
  снова → новые ноты звучат; быстрый двойной CC84 в одном drain → тоггл
  дважды (легально, негатив-тест); сменившийся active_part — fs_mute
  per-part (у каждой части свой флаг).
- Негатив: ch9 CC80 — гвард ch9 раньше (drum-канал не управляет); CC79/85 —
  cc_map как раньше; config старого формата (port_name Option) — миграция;
  hand-edited port_names длины ≠ ожидаемой — как есть (порт не найден =
  не коннектится).
- ~~~timeout~~ — n/a; ~~~clock-skew~~ — tap по одному samples-счётчику, n/a.

---

### Task 1: конфиг + мультипорт MIDI-входа

**Files:** Modify `src/config.rs` (MidiConfig: port_name Option → port_names
Vec<String> + serde-миграция), `src/init.rs` (243-264: Vec-коннект),
`src/lib.rs` (146-159: midi_handle слот → Vec/Map + on_midi_reconnect
per-port), `src/gui/settings.rs` (apply_midi 967-987 diff add/remove; UI
780-782 dropdown → чекбокс-список), `src/gui/app_structs.rs`
(selected_midi_port: Option<String> → ports_selected: Vec<String>),
`src/headless.rs` (118/141/211: использует port_names[0] — задокументировать).

- [ ] Step 1: config.rs:
```rust
    /// Выбранные MIDI-входы (мультипорт: клавиатура + футсвич).
    /// Миграция: старый port_name: Option<String> → None→[], Some(n)→[n].
    #[serde(default, deserialize_with = "de_midi_port_names")]
    pub port_names: Vec<String>,
```
  (de_midi_port_names: попробовать новое поле port_names; fallback — старое
  port_name: Some → vec![n], None → vec![]; реализация — см. прецедент
  миграций config.rs. Тест: старый JSON → vec, новый JSON → vec, пустой → [].)
- [ ] Step 2: init.rs — цикл коннекта:
```rust
    // Коммент рядом (review round-2 #6): два колбэка на одном
    // Arc<Mutex<Producer>> = короткий blocking lock на midir-потоках
    // (не RT), дроп только при полном ринге — приемлемо.
    let mut midi_conns: Vec<MidiInputConnection<()>> = Vec::new();
    let mut midi_connected_names: Vec<String> = Vec::new();
    for name in &config.midi.port_names {
        if let Some(idx) = find_midi_port(&midi_port_names, name) {
            if let Ok(c) = midi::connect(idx, midi_tx_shared.clone(), note_state.clone(), pad_state.clone()) {
                midi_conns.push(c);
                midi_connected_names.push(name.clone());
            }
        }
    }
```
  (fallback «Some(0)» старого кода — ТОЛЬКО если port_names пуст и порт 0
  существует: сохранить поведение «ничего не выбрано = нет коннекта».)
- [ ] Step 3: lib.rs — midi_handle: Arc<Mutex<Option<Connection>>> →
  `midi_handles: Arc<Mutex<Vec<(String, MidiInputConnection<()>)>>>`;
  on_midi_reconnect(port_name): найти по имени → заменить; нет такого →
  добавить (diff add/remove вместо замены одного слота — review C2:
  чекбокс-галочка второго порта не должна убивать первый). Все вызовы
  замыкания по компилятору.
- [ ] Step 4: settings.rs apply_midi → apply_midi_changes: diff
  ports_selected против подключённых: новые — connect, убранные — drop.
  UI: dropdown 780-782 → чекбокс-список (клик = toggle в ports_selected +
  apply). headless.rs — port_names[0] + комментарий.
- [ ] Step 5: gates: clippy; cargo test; rt_safety; golden_fx; экран —
  SMK-37 и FootCtrlPlus подключены одновременно, ноты с клавы работают.
- [ ] Step 6: потребители midi_connected_name(s)/midi_connected_port — init.rs:112/259, gui/mod.rs:386 (midi_connected_port init), 392 (selected_midi_port ← port_name), settings.rs:973/982, gui/mod.rs:857 (display «MIDI: …» — склейка имён через « + »). Все compile-driven, типы менять В СТОРОНУ Vec.
- [ ] Step 7: коммит `feat: multi-port MIDI input — connect all selected ports (footswitch prep)`.

### Task 2: RT-безопасный экшен-lookup + CC80 REC + CC82/83 octave

**Files:** Modify `src/synth/mod.rs` (поля fs_actions [u8;4] + CC-перехват +
SetFootswitchActions хендлер), `src/synth/events.rs` (новый variant),
`src/gui/settings.rs` (push при смене dropdown'ов — после Task 3; на этом
этапе — дефолт), `src/synth/tests.rs` (тесты).

- [ ] Step 1: failing-тесты (SynthEngine harness, CC через handle_event):
  CC80 press → master_rec_atom ≠ idle; CC80 press после close-шагов →
  закрыт; CC80 release → no-op; CC82 → parts[active].transpose == −12;
  CC83 → 0; CC82 при −24 → −24; CC79 → cc_map-путь (не перехвачен);
  CC84 press → no-op заглушка (до Task 4); CC81/bpm — НЕ ЗДЕСЬ, это Task 3
  (review #1: Task 2 гейт не может пройти без Task 3-пламбминга).
- [ ] Step 2: synth/mod.rs:
```rust
    /// Действия кнопок футсвича — RT-копия, обновляется из GUI через
    /// ControlEvent::SetFootswitchActions (config на GUI-потоке, читать
    /// оттуда с RT нельзя — review C1).
    fs_actions: [u8; 4], // init: [REC, TAP, OCT_DOWN, OCT_UP]
```
  events.rs: `SetFootswitchActions([u8; 4])` (Copy, fanout exhaustive match'ей
  по компилятору; headless-arms — no-op).
  CC-хендлер после ch9-гварда (1214), ДО breath/expression (1221):
```rust
                // FootCtrlPlus (юзер 2026-12-04): CC 80-83 — действия ногой,
                // CC84 — combo mute (Task 4). Перехват ДО cc_map/learn/CC1-4
                // (CC80-83 как mod-источники отключены — намеренно).
                if (80..=84).contains(&cc) {
                    if value >= 64 {
                        let action = if cc == 84 { FsAction::Noop } else { self.fs_actions[(cc - 80) as usize] };
                        match action { /* Task 2: REC/OCT_DOWN/OCT_UP; MUTE появится в Task 4 */ }
                    }
                    return;
                }
```
  Действия: REC → self.master_toggle_record() (прецедент прямых вызовов
  mod.rs:1184-1206); OCT_DOWN/UP → SetPartTranspose ABSOLUTE на
  active_part.load(Relaxed), next = (transpose as i16 ± 12).clamp(−24, 24)
  as i8 (i16-арифметика — review #9: i8-overflow паника в debug при
  hand-edited state), `let _ = self.handle_control(SetPartTranspose{..})`
  (must_use — review I2); Noop-арм — пусто (CC84 заглушка до Task 4).
- [ ] Step 3: gates: clippy; cargo test; rt_safety; golden_fx.
- [ ] Step 4: коммит `feat: FootCtrlPlus CC 80-83 — looper rec, octave shift on active part (user decision 2026-12-04)`.

### Task 3: tap tempo

**Files:** Modify `src/synth/mod.rs` (поле samples_played: u64 — increment в
tick_block рядом с mute_gain-блоком; поля tap_last: u64, tap_armed: bool;
footswitch_tap_tempo()), тест из Task 2 Step 1 (CC81/bpm — переносится сюда).

- [ ] Step 1: failing-тест CC81 (из Task 2 Step 1 Task-1 списка) — перенос
  сюда: тапы инжектятся tick-шагами BLOCK_SIZE (мастер_rec_sync:35-60
  прецедент), 0.5 c = шаги BLOCK_SIZE*sr_сек.
- [ ] Step 2: реализация:
```rust
    /// Tap tempo футсвичом: интервал двух последних тапов → BPM
    /// (юзер 2026-12-04). Вне [0.2, 2.0] c — сброс серии.
    fn footswitch_tap_tempo(&mut self) {
        let now = self.samples_played;
        let prev = self.tap_last;
        self.tap_last = now;
        if self.tap_armed {
            let sec = now.saturating_sub(prev) as f32 / self.sample_rate;
            if (0.2..=2.0).contains(&sec) {
                self.drum_engine.sequencer.bpm = 60.0 / sec; // SSOT, как BPM-слайдер (mod.rs:1722)
            } else {
                self.tap_armed = false; // серия сброшена (мимо ритма)
            }
        } else {
            self.tap_armed = true;
        }
    }
```
  (BPM-SSOT — review #6: единственная запись = sequencer.bpm, LFO/Arp/лупер
  наследуют per-block; GUI-поле BPM отстает до касания слайдера — accepted,
  спека F3.)
- [ ] Step 3: gates + коммит `feat: tap tempo on footswitch CC81 — interval of last two taps (user decision 2026-12-04)`.

### Task 4: fs-mute — естественный mute (ОТДЕЛЬНЫЙ флаг)

**Files:** Modify `src/synth/part.rs` (поле fs_mute: bool, init false),
`src/synth/mod.rs` (CC84-действие + гейт в route_note_on), тесты.

- [ ] Step 1: failing-тест: Part gated (BASS), нота звучит → fs_mute = true →
  голос в release (is_releasing), новые root_on → Suppress/не звучат;
  fs_mute = false → новые ноты звучат. Плюс pedal-held нота при fs_mute →
  natural decay (не click).
- [ ] Step 2: реализация: Part поле `pub(super) fs_mute: bool` (init false,
  рядом с root_held). Переход:
```rust
    /// fs-mute (футсвич C+D): естественно затухает — голоса в release-
    /// огибающие + гейт новых нот. ОТДЕЛЬНО от part.mute/mute_gain (те —
    /// 5ms-микс с мгновенной тишиной; blast radius GUI/preset не задет —
    /// review C3/C4).
    pub(super) fn set_fs_mute(&mut self, sampler: &mut SamplerEngine, idx: usize, on: bool) {
        // SamplerEngine параметр: SF2-release идёт через
        // sampler.part_all_notes_off(idx) (sampler.rs:538) — метод на
        // ENGINE, не на Part (review round-2 #3).
        if self.fs_mute == on { return; }
        self.fs_mute = on;
        if on {
            // natural decay: DSP-голоса в release; SF2 — канальный release.
            for v in &mut self.voices {
                if v.active && !v.is_releasing() { v.note_off(); }
            }
            sampler.part_all_notes_off(idx);
        }
    }
```
  route_note_on — метод SYNTHENGINE (mod.rs:519), НЕ Part: гейт в mod.rs
  после range-гейта: `if self.parts[i].fs_mute { return false; }`
  (центральный узел — покрывает живую игру/арп/секв, mod.rs:2315/2385/2402 —
  review round-2 #4). SF2-ветка route_note_off: fs_mute-нота offs —
  обычные (rustysynth release).
- [ ] Step 3: mod.rs CC84-действие в перехвате Task 2 (match arm MUTE):
```rust
                            FS_MUTE => {
                                let part = self.active_part.load(Ordering::Relaxed) as usize;
                                let (p, s) = self.parts.split_at_mut(part);
                                let (part, sampler) = s.split_at_mut(1);
                                part[0].set_fs_mute(&mut sampler[0].sampler, part, !part[0].fs_mute);
                            }
```
  (split_at_mut — borrow-splitter Part/SamplerEngine; РЕШЕНИЕ ПРИ
  ИМПЛЕМЕНТАЦИИ: если split_at_mut неудобен — временный RefCell/прямой вызов
  без Part-метода, главное — RT-безопасно и без дубля логики.)

```
- [ ] Step 4: gates: clippy; cargo test; rt_safety; golden_fx.
- [ ] Step 5: коммит `feat: CC84 — fs-mute with natural decay on active part (footswitch combo C+D)`.

### Task 5: Settings UI — порты-чекбоксы + footswitch-action dropdowns

**Files:** Modify `src/gui/settings.rs` (секция MIDI: чекбоксы; новая секция
Footswitch: 4 dropdown FOOTSWITCH_ACTIONS ↔ config.ui.footswitch_actions,
сохранение mark_config_dirty + push SetFootswitchActions), `src/config.rs`
(ui.footswitch_actions Vec<String> serde-default).

- [ ] Step 1: config.rs ui-секция:
```rust
    /// Действия кнопок футсвича (CC 80-83), индексы FOOTSWITCH_ACTIONS.
    #[serde(default = "default_footswitch_actions")]
    pub footswitch_actions: Vec<String>, // normalize-on-load до 4
```
  (Vec + normalize — review M3: [String;4] при кривом JSON валит весь конфиг.)
- [ ] Step 2: Settings UI (рядом с MIDI-портами): 4 dropdown'а
  FOOTSWITCH_ACTIONS ↔ config, mark_config_dirty + push
  SetFootswitchActions (конверт String→индекс; config на GUI-потоке — ок).
  СТАРТОВОЕ ПРИМЕНЕНИЕ (review round-2 #1): при init (send_initial_presets/
  App::new, где доступен ctrl_tx) — push SetFootswitchActions из config,
  ИНАЧЕ после рестарта движок молча крутит дефолты до касания dropdown.
  Тест: config footswitch_actions = кастом → после init fs_actions == кастом.
- [ ] Step 3: gates + коммит `feat: Settings — footswitch action dropdowns, persisted (user decision 2026-12-04)`.

### Task 6: Верификация

- [ ] Step 1: полный гейт: clippy / cargo test / rt_safety / deny / goldens.
- [ ] Step 2: PR → squash → rebuild → launch → ЭКРАН (юзер): кнопки ногой —
  REC/темп/октавы; C+D — mute с естественным затуханием; SMK-37 играет
  одновременно; чекбоксы портов в Settings.

## Out of scope
- «Learn»-режим назначения (CC фиксированы 80-84 перепрошивкой).
- Банки E/F (A+B свободно — вернёмся при > 8 действий).
- Педаль-роли (chord freeze / note hold / delay freeze) — IDEAS.md.
- #28 сустейн-лупер — отдельно, после решения юзера (А/Б).
- GUI-фидбек BPM/transpose (отстают до касания — accepted, спека F3/F4).

# Root-режим: октава корня от сплита (не от клавиатуры) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

anchor-checked: 2026-11-08 (HEAD 6efef6b; root_on после latch-мержа #117 —
part.rs, сигнатуры/поля: root_held, root_active, min_note/max_note, NOTE_MODE_*)

**Goal:** в NOTE_MODE_ROOT корень нормализуется в нижнюю октаву диапазона
парта (сплита): сыграл аккорд у низа или у верха сплита — бас звучит на
ОДНОЙ и той же ноте (pitch-class корня, октава от `min_note`). Канон
аранжерных басов.

**Architecture:** в `root_on` (part.rs), ТОЛЬКО для ветки NOTE_MODE_ROOT,
после вычисления `target` добавить нормализацию октавы в [min_note, max_note]
с якорем у нижней границы. Bass-режим НЕ трогается (игрок осознанно двигает
октавы — следование сыгранному оставляем). Лэтч/выходы latch (#117) работают
поверх без изменений. POXY/play_mode 3 bypass не задет (выход раньше).

**Tech Stack:** Rust; state-based тесты в src/synth/tests.rs рядом с
latch-тестами (harness `latch_part` уже есть); существующие ROOT-тесты
пересчитываются под нормализованную октаву (behavior change по решению юзера
2026-11-09 «рут от сплита»).

**Проверенные факты (HEAD 6efef6b):**
- part.rs root_on (~602-642): `held[raw]=true`; стек-буфер held; `min_held`;
  NOTE_MODE_ROOT → `detect_root(held)` → pc → `delta = (min_held − pc)
  rem_euclid 12` → `target = min_held.saturating_sub(delta)`; Bass → min_held;
  затем re-key/Suppress по root_active; POXY/play_mode 3 bypass раньше.
- Нормализации октавы в root_on НЕТ: target живёт в октаве min_held —
  бас прыгает на октавы в зависимости от позиции аккорда в сплите
  (юзер-репорт 2026-11-08: «рут должен вычисляться от сплита»).
- Диапазон парта: `self.min_note` / `self.max_note` (pub(super), u8; caller
  route_note_on гейтит raw по [lo,hi] ДО root_on — все held внутри диапазона).
- root_off (latch, #117): отпускания не пере-детектят; полный отпуск → сброс.
  Нормализация на off-стороне не нужна.
- Существующие ROOT-тесты (src/synth/tests.rs): root_mode_* на парте с
  дефолтным диапазоном — их ожидания таргета пересчитываются (нормализация
  меняет абсолютные значения, семантика «корень аккорда» — нет).
- Полифония/arp bypass — не задеты.

---

## Test Cases (from the requirement)

- TC1 (главный, юзер-сценарий): part с диапазоном [48..=72], mode=ROOT;
  аккорд C-E-G у низа (48/52/55) → корень 48; полный отпуск; аккорд C-E-G у
  верха (60/64/67) → корень ТОЖЕ 48 (одна нота баса независимо от позиции
  аккорда). Сейчас второй случай даст 60.
- TC2: другая тональность — F-A-C (53/57/60) в том же [48..=72] → корень 53
  (pc F=5; октава от 48: 48+5=53 ∈ диапазон).
- TC3 (якорь у min_note, pc ниже границы): диапазон [50..=74], аккорд
  C-E-G (60/64/67) → pc 0; база = 48 (октавная граница ниже 50), 48 < 50 →
  +12 → 60. Итог 60 (первая C-октава ВНУТРИ диапазона).
- TC4 (узкий диапазон, clamp сверху): диапазон [60..=68] (ширина < 12),
  аккорд C-E-G (60/64/67) → база 48, +12 → 60 ≤ 68 ✓ → 60. Аккорд B-D-F#...
  (71/74/78 — 74/78 вне диапазона, не сработают) — взять входящие 60..=68:
  H-D (62/66) некордовый → фолбэк Bass-min_held=62 (фолбэк НЕ нормализуется?
  НЕТ — нормализация применяется и к фолбэку: 62 ∈ [60,68] → 62).
- TC5 (Bass-режим не задет): mode=BASS, тот же [48..=72]: on 60 → Sound 60
  (не 48!) — регресс-замок.
- TC6 (latch поверх): TC1-сценарий + latch-продолжение (root_off(52)/root_off(48)
  → Latch, root_active == Some(48); полный отпуск → Release{48}).
- TC7 (async-дозревание): on 67 → Sound 67-нормализованный; +55 → re-key на
  нормализованный корень {55,67} — дозревание сохранено, только октава от
  сплита.
- Негатив: POXY — bypass; ghost off — существующие ветки; диапазон 1..=127 —
  существующие root_mode тесты пересчитаны (нормализация с lo=0 даёт
  pc-в-нижней-октаве).
- Смена min_note/max_note ПРИ зажатом корне (SetPartFull/range edit):
  root_active хранит старый таргет — следующий on ре-кейит в новый диапазон
  (Sound с release), off отпускает stale ноту — оба benign (review M6).
- ~~~timeout/clock~~ — n/a; ~~~конкурентность~~ — RT однопоточный.

---

### Task 1: characterization (RED) — state-based

**Files:** Create tests in `src/synth/tests.rs` (рядом с latch-тестами;
harness `latch_part` + установка `part.min_note/max_note` перед онами).

- [ ] Step 1: тесты по TC1/TC2/TC3/TC5/TC6 (TC4-узкий — в Task 2 как крайний
  кейс, тоже RED-первым). ГЛАВНОЕ (review M4): TC1 жмёт ПОЛНЫЙ аккорд с
  Suppress-ассертами — тестируется детект-путь, не только одиночные ноты:
```rust
    #[test]
    fn root_octave_normalized_to_split_bottom() {
        let mut part = latch_part(crate::synth::events::NOTE_MODE_ROOT);
        part.min_note = 48; part.max_note = 72;
        // Аккорд у НИЗА сплита: 48 → Sound{None,48}; 52/55 → Suppress
        // (detect_root даёт тот же нормализованный таргет 48)
        assert_eq!(part.root_on(48), RootDecision::Sound { release: None, note: 48 });
        assert_eq!(part.root_on(52), RootDecision::Suppress);
        assert_eq!(part.root_on(55), RootDecision::Suppress);
        assert_eq!(part.root_active, Some(48));
        for n in [48, 52, 55] { part.root_off(n); }
        assert_eq!(part.root_active, None);
        // ТОТ ЖЕ аккорд у ВЕРХА сплита: 60 → RED (сейчас Sound{None,60});
        assert_eq!(part.root_on(60), RootDecision::Sound { release: None, note: 48 }); // нормализация
        assert_eq!(part.root_on(64), RootDecision::Suppress);
        assert_eq!(part.root_on(67), RootDecision::Suppress);
        assert_eq!(part.root_active, Some(48));
        // TC2 (F-мажор): полный отпуск → F-A-C (53/57/60) → Sound{None,53}
        for n in [60, 64, 67] { part.root_off(n); }
        assert_eq!(part.root_on(53), RootDecision::Sound { release: None, note: 53 });
    }
```
  (Walk-проверка: [48..=72], on 60/64/67 → min_held 60, detect C → таргет
  60 → нормализация pc 0 → t=(48/12)*12+0=48 ∈ [48,72] → 48. Suppress на
  64/67: таргет 48 == root_active.)
- [ ] Step 2: `cargo test --lib` → RED на нормализованных ожиданиях
  (сейчас таргет = октава min_held); существующие root_mode тесты зелёные
  (их обновляет Task 2).
- [ ] Step 3: коммит `test: root octave normalized to split — characterization (red)`.

### Task 2: реализация + пересчёт существующих ROOT-тестов

**Files:** Modify `src/synth/part.rs` (root_on NOTE_MODE_ROOT-ветка),
`src/synth/tests.rs` (пересчёт существующих root_mode_* ожиданий).

- [ ] Step 1: в root_on — ПОСЛЕ `let target = match self.note_mode {...}`
  (match стал `let mut`), ПЕРЕД `match self.root_active`, с ЯВНЫМ гвардом по
  режиму (review I1: без гварда нормализовался бы и Bass — нарушение скоупа):
```rust
        // Октава корня — ОТ СПЛИТА (юзер-решение 2026-11-09, канон
        // аранжерных басов): pitch-class корня ставится в ближайшую к
        // min_note октаву внутри [min_note, max_note]; позиция аккорда
        // в сплите на бас не влияет. ТОЛЬКО ROOT: Bass следует сыгранной
        // октаве. ОГРАНИЧЕНИЕ: сплит уже 12 полутонов может отдать другой
        // pitch-class у границы (в диапазоне нет представителя pc) —
        // clamp осознанный (review M3).
        if self.note_mode == NOTE_MODE_ROOT {
            let pc = (target % 12) as i16;
            let (lo, hi) = (self.min_note as i16, self.max_note as i16);
            let mut t = (lo / 12) * 12 + pc;
            if t < lo { t += 12; }
            if t > hi { t -= 12; }
            target = t.clamp(lo, hi) as u8;
        }
```rust
            // Октава корня — ОТ СПЛИТА (юзер-решение 2026-11-09, канон
            // аранжерных басов): pitch-class корня ставится в ближайшую к
            // min_note октаву внутри [min_note, max_note]; позиция аккорда
            // в сплите на бас не влияет.
            let pc = (target % 12) as i16;
            let (lo, hi) = (self.min_note as i16, self.max_note as i16);
            let mut t = (lo / 12) * 12 + pc;
            if t < lo { t += 12; }
            if t > hi { t -= 12; }
            target = t.clamp(lo, hi) as u8;
```
  (Bass-ветка — без нормализации; фолбэк detect_root → тоже нормализуется —
  блок общий для Root-исхода.)
- [ ] Step 2: visibility: `min_note`/`max_note` — уже pub(super)? (route_note_on
  читает их из tuple — поле доступно в part.rs всегда; проверка не нужна —
  обращение self.min_note внутри Part.)
- [ ] Step 3: пересчитать существующие ROOT-тесты (root_mode_follows_chord_root...,
  latch-тесты TC2-root-ветка, root_mode_high_note_does_not_raise_root...) —
  ожидания таргета = нормализованные (для дефолтного диапазона 0..127:
  корень = pc в нижней октаве, напр. C → 0). Сценарии не менять.
  ИСКЛЮЧЕНИЕ (review M5): root_mode_low_octave_no_wrap_no_panic —
  saturating-таргет 1→0 имеет pc 0 → нормализация даёт 0 = ожидания
  НЕ МЕНЯЮТСЯ, тест остаётся байт-в-байт.
- [ ] Step 4: gates: `cargo clippy --all-targets -- -D warnings`; `cargo test`
  (все зелёные, включая Task 1); `cargo test --test golden_fx`
  (пресеты POLY — не задет; ROOT-пресеты в factory? grep note_mode в
  FACTORY_PRESETS — если есть ROOT-пресеты, red = реальный sound change →
  STOP и сверить с юзером); `cargo test --features rt-assert --test rt_safety`.
- [ ] Step 5: коммит `feat: Root mode octave anchored to split range — bass register independent of chord position (user decision 2026-11-09)`.

### Task 3: Верификация

- [ ] Step 1: полный гейт: clippy / cargo test / rt_safety / deny / goldens.
- [ ] Step 2: PR → squash → rebuild → launch → ЭКРАН (юзер): аккорд у низа
  сплита и у верха — бас звучит на одной и той же ноте.

## Out of scope
- Bass-режим (следование сыгранной октаве — осознанный выбор).
- Опция «якорь = последняя нажатая октава» — не выбрана.
- Полифония/arp bypass.

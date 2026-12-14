//! Quantized master recording: looper starts at the pattern boundary,
//! петля = РОВНО 1 цикл паттерна, закрывается сама на его конце (#30 sync).

use mini_midi_synth::synth::looper::LooperState;
use mini_midi_synth::synth::{ControlEvent, MidiEvent, SynthEngine};
use std::sync::atomic::Ordering;

// Sustain capture — DAW-canonical (user decision 2026-12-04, заменяет
// deferred note-off дизайн b510437/79af4f2).
//
// Note-off пишется ВСЕГДА в момент отпускания клавиши (никакого defer,
// pending и flush). Педаль пишется ОТДЕЛЬНОЙ дорожкой событий в петлю
// (note=64, part_id=255, velocity 1/0 = down/up) и РЕПЛЕИТСЯ: при
// воспроизведении луп нажимает/отпускает ОБЩУЮ глобальную педаль —
// реплеенные ноты сустейнятся ровно как сыграны (принятый trade-off:
// реплей педали давит педаль для всех партов, как CC64-дорожка в DAW).
//
// Все тесты атомарные (handle_control + tick_block), как tc13/tc14.
// Позиции в display() нормированы на ДЛИНУ закрытой петли: во время
// безостановочного захвата тики непрерывны (mod.rs:2246), поэтому assert'ы
// по позициям делаются после закрытия петли (Rec -> граница -> Playing).

const SR: f32 = 48_000.0;

const BLOCK: usize = 64;

fn engine() -> SynthEngine {
    let mut e = SynthEngine::new(SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    e
}

/// Advance `blocks` audio blocks (tick_block takes two buffers, len = slice).
fn run(e: &mut SynthEngine, blocks: usize) {
    let mut l = [0.0f32; BLOCK];
    let mut r = [0.0f32; BLOCK];
    for _ in 0..blocks {
        e.tick_block(&mut l, &mut r);
    }
}

/// Blocks per 16th step at 120 BPM: 48000*60/(120*4) = 6000 samples/step;
/// 6000/64 = 93.75 -> 94.
fn steps(blocks: usize) -> usize { blocks * 94 }

const SILENCE: f32 = 1e-3;

/// Peak amplitude over `blocks` blocks (sustain_audit canon).
fn render_peak(e: &mut SynthEngine, blocks: usize) -> f32 {
    let mut l = [0.0f32; BLOCK];
    let mut r = [0.0f32; BLOCK];
    let mut peak = 0.0f32;
    for _ in 0..blocks {
        l.fill(0.0);
        r.fill(0.0);
        e.tick_block(&mut l, &mut r);
        for i in 0..BLOCK {
            peak = peak.max(l[i].abs()).max(r[i].abs());
        }
    }
    peak
}

#[test]
fn tc1_start_at_boundary() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::MasterPlay); // drums playing from step 0
    run(&mut e, steps(5)); // playhead ~step 5
    let _ = e.handle_control(ControlEvent::MasterRecord);
    assert_eq!(e.master_rec_state_atom().load(Ordering::Relaxed), 1, "armed");
    assert!(matches!(e.looper.state, LooperState::Idle), "not capturing until boundary");
    run(&mut e, steps(12)); // crosses the boundary
    assert_eq!(e.master_rec_state_atom().load(Ordering::Relaxed), 2, "capturing");
    assert_eq!(e.master_rec_cycle_atom().load(Ordering::Relaxed), 1);
    assert!(
        matches!(e.looper.state, LooperState::Recording | LooperState::Overdubbing),
        "capture started at boundary"
    );
}

#[test]
fn tc2_multi_cycle_capture() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // до границы: старт (играется цикл 1)
    assert!(matches!(e.looper.state, LooperState::Recording));
    // цикл 1: нота 60 (part 0)
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    run(&mut e, steps(16)); // граница цикла 1 — не закрывает (pending ещё нет)
    let _ = e.handle_control(ControlEvent::MasterRecord); // попросили закрыть
    // цикл 2 (закрывающий): нота 67 в его начале
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 67, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 67 });
    run(&mut e, steps(16)); // граница: закрылось
    assert!(matches!(e.looper.state, LooperState::Playing), "closed at the boundary");
    // Петля = ровно 2 цикла
    assert!(
        (e.looper.loop_len_ticks() as i64 - 2 * 96000).abs() <= 64,
        "loop = 2 cycles: got {}", e.looper.loop_len_ticks()
    );
    assert!(e.looper.len() >= 4, "notes from both cycles captured");
    // TC-B: нота цикла 2 живёт во второй половине петли
    {
        let disp = e.looper.display();
        let disp = disp.lock().unwrap();
        let second_half = disp.events.iter()
            .filter(|ev| ev.velocity > 0 && ev.position > 0.4)
            .count();
        assert!(second_half >= 1, "cycle-2 note lives in the second half");
        let _guard = disp; // держим guard до конца блока
    }
}

#[test]
fn tc3_no_autoclose_without_second_press() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord);
    run(&mut e, steps(13)); // старт
    run(&mut e, steps(16) * 3); // 3 цикла без нажатий
    assert!(
        matches!(e.looper.state, LooperState::Recording | LooperState::Overdubbing),
        "no second press = still capturing"
    );
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(&mut e, steps(16)); // закрывающая граница
    assert!(matches!(e.looper.state, LooperState::Playing));
    // 4 цикла сыграно (стартовый + 3): total = cycles+1
    assert!(
        (e.looper.loop_len_ticks() as i64 - 4 * 96000).abs() <= 64,
        "4 cycles captured: got {}", e.looper.loop_len_ticks()
    );
}

#[test]
fn tc4_free_mode_immediate() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::MasterRecord); // drums stopped
    assert!(e.drum_engine.sequencer.playing, "auto-play");
    assert!(matches!(e.looper.state, LooperState::Recording), "free mode: raw immediate capture");
    let _ = e.handle_control(ControlEvent::MasterRecord);
    assert!(matches!(e.looper.state, LooperState::Playing), "immediate finish");
}

#[test]
fn tc5_master_stop_clears_pending() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(4));
    let _ = e.handle_control(ControlEvent::MasterRecord); // armed
    let _ = e.handle_control(ControlEvent::MasterStop);
    assert_eq!(e.master_rec_state_atom().load(Ordering::Relaxed), 0);
    assert!(matches!(e.looper.state, LooperState::Idle));
}

#[test]
fn tc8_rearm_cancel() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(6));
    let _ = e.handle_control(ControlEvent::MasterRecord); // armed
    let _ = e.handle_control(ControlEvent::MasterRecord); // cancel before boundary
    assert_eq!(e.master_rec_state_atom().load(Ordering::Relaxed), 0, "disarmed");
    run(&mut e, steps(10));
    assert!(matches!(e.looper.state, LooperState::Idle), "never started");
}

#[test]
fn tc9_multitrack_records_only_sounding_parts() {
    let mut e = engine();
    // Сплит: part 0 = 0..59 (transpose +12), part 1 = 60..127
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 1, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartRange { part: 0, min_note: 0, max_note: 59 });
    let _ = e.handle_control(ControlEvent::SetPartRange { part: 1, min_note: 60, max_note: 127 });
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: 12 });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // граница: захват идёт
    // Ноты с обеих рук
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 40, velocity: 100 }); // part 0
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 72, velocity: 100 }); // part 1
    run(&mut e, 94);
    for n in [40u8, 72u8] {
        e.handle_event(MidiEvent::NoteOff { channel: 0, note: n });
    }
    run(&mut e, 94);
    {
        let disp = e.looper.display();
        let disp = disp.lock().unwrap();
        let ons: Vec<_> = disp.events.iter().filter(|ev| ev.velocity > 0).collect();
        assert!(ons.iter().any(|ev| ev.note == 40 && ev.part_id == 0), "40 -> part 0");
        assert!(ons.iter().any(|ev| ev.note == 72 && ev.part_id == 1), "72 -> part 1");
        assert!(!ons.iter().any(|ev| ev.note == 40 && ev.part_id == 1), "40 must NOT tag part 1");
        let offs = disp.events.iter().filter(|ev| ev.velocity == 0).count();
        assert!(offs <= 4, "no 15-per-note garbage offs: got {offs}");
    }
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(&mut e, steps(16));
    assert!(matches!(e.looper.state, LooperState::Playing));
}

#[test]
fn tc10_rec_after_close_starts_fresh() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // старт
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    run(&mut e, steps(16)); // цикл 1 завершён
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(&mut e, steps(16)); // граница: Playing, петля = 1 цикл
    assert!(matches!(e.looper.state, LooperState::Playing));
    let old_len = e.looper.len();
    assert!(old_len > 0);

    // Rec после закрытия = НОВАЯ запись: петля стёрта, свежий арм
    let _ = e.handle_control(ControlEvent::MasterRecord);
    assert!(matches!(e.looper.state, LooperState::Idle), "old loop cleared");
    assert_eq!(e.looper.len(), 0, "old events wiped");
    run(&mut e, steps(16)); // граница: свежий захват
    assert!(matches!(e.looper.state, LooperState::Recording));
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 72, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 72 });
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть свежий
    run(&mut e, steps(16));
    assert!(matches!(e.looper.state, LooperState::Playing));
    // В петле только новая нота — старой 60 нет
    {
        let disp = e.looper.display();
        let disp = disp.lock().unwrap();
        let ons: Vec<_> = disp.events.iter().filter(|ev| ev.velocity > 0).collect();
        assert!(ons.iter().any(|ev| ev.note == 72), "fresh capture recorded");
        assert!(!ons.iter().any(|ev| ev.note == 60), "old loop content must be gone");
    }
}

/// MasterStop ПОСЛЕ закрытия capture не должен трогать готовый луп:
/// looper_capture_quantized остаётся true (гейтит стирание свежего захвата),
/// но looper_rec_cycles == 0 — без guard'а trim_after(0) стирает все события
/// (regression: review fix trim guard).
#[test]
fn tc13_stop_after_close_keeps_loop() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // граница: захват
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(&mut e, steps(16)); // граница: Playing
    assert!(matches!(e.looper.state, LooperState::Playing));
    let events_before = e.looper.len();
    assert!(events_before > 0);

    let _ = e.handle_control(ControlEvent::MasterStop);
    assert!(e.looper.len() == events_before, "loop events intact after stop");
    assert!(
        (e.looper.loop_len_ticks() as i64 - 96000).abs() <= 64,
        "loop length unchanged: {}", e.looper.loop_len_ticks()
    );
}

/// MasterStop в середине ЗАХВАТА (не закрытия) обрезает луп до записанных
/// циклов — audit rhythm #2.
#[test]
fn tc14_stop_mid_capture_trims() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // граница: захват, cycle 1
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    run(&mut e, steps(16)); // граница: cycle 2 (looper_rec_cycles = 2)
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 67, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 67 });
    let _ = e.handle_control(ControlEvent::MasterStop); // посреди захвата
    // master_stop останавливает всё: Recording -> Playing -> Idle
    assert!(matches!(e.looper.state, LooperState::Idle));
    // Цикл ~96000 тиков: петля = 2 цикла, cycle-2 нота жива, cycle-3 тишины нет
    assert!(
        (e.looper.loop_len_ticks() as i64 - 2 * 96000).abs() <= 64,
        "loop trimmed to 2 cycles: got {}", e.looper.loop_len_ticks()
    );
    {
        let disp = e.looper.display();
        let disp = disp.lock().unwrap();
        let ons: Vec<_> = disp.events.iter().filter(|ev| ev.velocity > 0).collect();
        assert!(ons.iter().any(|ev| ev.note == 60), "cycle-1 note kept");
        assert!(ons.iter().any(|ev| ev.note == 67), "cycle-2 note kept");
    }
}

#[test]
fn tc11_overdub_layer_boundary_aligned() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // старт
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    // Закрыть в ПЕРВОМ цикле: Rec до его границы → петля = 1 цикл
    run(&mut e, steps(10));
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(&mut e, steps(6)); // граница: Playing, петля = 1 цикл
    let len_before = e.looper.len();
    assert!(matches!(e.looper.state, LooperState::Playing));

    // Слой: Ovr → на границе Overdubbing
    let _ = e.handle_control(ControlEvent::MasterOverdub);
    assert!(matches!(e.looper.state, LooperState::Playing), "waits for boundary");
    run(&mut e, steps(16)); // граница: overdub started
    assert!(matches!(e.looper.state, LooperState::Overdubbing));
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 65, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 65 });
    let _ = e.handle_control(ControlEvent::MasterOverdub); // закрыть слой
    run(&mut e, steps(16)); // граница: Playing
    assert!(matches!(e.looper.state, LooperState::Playing));
    // Длина петли не изменилась; слой записан
    assert!(
        (e.looper.loop_len_ticks() as i64 - 96000).abs() <= 64,
        "loop length unchanged: {}", e.looper.loop_len_ticks()
    );
    assert!(e.looper.len() > len_before, "layer captured");
}

#[test]
fn tc12_cycle_remove_cuts_last_cycle() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // граница: захват, cycle 1
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    run(&mut e, steps(16)); // граница: cycle 2
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 67, velocity: 100 }); // плохая нота в cycle 2
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 67 });
    let _ = e.handle_control(ControlEvent::CaptureCycleRemove); // −1: убрать cycle 2
    run(&mut e, steps(8)); // доигрываем до границы (уже в урезанном cycle 1→2)
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(&mut e, steps(16));
    assert!(matches!(e.looper.state, LooperState::Playing));
    {
        let disp = e.looper.display();
        let disp = disp.lock().unwrap();
        let ons: Vec<_> = disp.events.iter().filter(|ev| ev.velocity > 0).collect();
        assert!(ons.iter().any(|ev| ev.note == 60), "cycle-1 note kept");
        assert!(!ons.iter().any(|ev| ev.note == 67), "cycle-2 note removed");
    }
}

// ---------------------------------------------------------------------------
// Sustain capture (DAW-canonical: offs at key release, pedal as loop events)
// ---------------------------------------------------------------------------

/// (position, layer_id) of every recorded event for `note`;
/// `off = true` -> note-offs (velocity 0), `off = false` -> note-ons.
fn note_events(e: &SynthEngine, note: u8, off: bool) -> Vec<(f32, u8)> {
    let disp = e.looper.display();
    let disp = disp.lock().unwrap();
    disp.events
        .iter()
        .filter(|ev| {
            ev.note == note && if off { ev.velocity == 0 } else { ev.velocity > 0 }
        })
        .map(|ev| (ev.position, ev.layer_id))
        .collect()
}

/// (position, velocity) of recorded sustain-pedal lane events
/// (note = 64, part_id = 255): velocity 1 = pedal down, 0 = up.
fn pedal_events(e: &SynthEngine) -> Vec<(f32, u8)> {
    let disp = e.looper.display();
    let disp = disp.lock().unwrap();
    disp.events
        .iter()
        .filter(|ev| ev.note == 64 && ev.part_id == 255)
        .map(|ev| (ev.position, ev.velocity))
        .collect()
}

/// Close a capturing loop the tc13 way: Rec now, boundary next -> Playing,
/// петля = ровно 1 цикл (96000 тиков), позиции display() нормированы.
fn close_one_cycle(e: &mut SynthEngine) {
    let _ = e.handle_control(ControlEvent::MasterRecord); // закрыть
    run(e, steps(16)); // граница: Playing
    assert!(matches!(e.looper.state, LooperState::Playing), "loop closed");
    assert!(
        (e.looper.loop_len_ticks() as i64 - 96000).abs() <= 64,
        "loop = 1 cycle: got {}", e.looper.loop_len_ticks()
    );
}

/// Start a quantized capture at the pattern boundary (tc13 pattern).
fn capture_at_boundary(e: &mut SynthEngine) {
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(e, steps(13)); // граница: захват, playback_tick ~0 (±блок)
}

/// Педаль внизу, нота под ней, pedal-up — off пишется В МОМЕНТ ОТПУСКАНИЯ
/// КЛАВИШИ (короткий, как сыграно), НЕ в pedal-up. Педальная дорожка: ровно
/// 2 события (down на нажатии ~0.065, up на отпускании ~0.193).
#[test]
fn sustain_offs_recorded_at_key_release() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // down ~6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // key-release ~6272
    run(&mut e, steps(2)); // ~тик 18560
    let _ = e.handle_control(ControlEvent::SetSustain { on: false }); // up ~18560
    close_one_cycle(&mut e);
    let offs = note_events(&e, 60, true);
    assert_eq!(offs.len(), 1, "ровно один off(60): {:?}", offs);
    assert!(
        offs[0].0 > 0.03 && offs[0].0 < 0.12,
        "off КОРОТКИЙ: в key-release (~0.065), НЕ в pedal-up (~0.193): {}", offs[0].0
    );
    let ons = note_events(&e, 60, false);
    assert_eq!(ons.len(), 1, "ровно один on(60)");
    let ped = pedal_events(&e);
    assert_eq!(ped.len(), 2, "ровно 2 педальных события (down/up): {:?}", ped);
    assert_eq!(ped[0].1, 1, "первое событие — pedal down");
    assert_eq!(ped[1].1, 0, "второе событие — pedal up");
    assert!(
        ped[0].0 > 0.03 && ped[0].0 < 0.12,
        "down на нажатии (~0.065): {}", ped[0].0
    );
    assert!(
        ped[1].0 > 0.14 && ped[1].0 < 0.25,
        "up на отпускании (~0.193): {}", ped[1].0
    );
}

/// Реплей: луп ВОСПРОИЗВОДИТ педаль — атом sustain переключается на
/// записанных down/up (down ~тик 6272, up ~18560), как CC64-дорожка в DAW.
#[test]
fn sustain_events_recorded_and_replayed() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // down ~6272
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // key-release ~6272
    run(&mut e, steps(2)); // ~тик 18560
    let _ = e.handle_control(ControlEvent::SetSustain { on: false }); // up ~18560
    close_one_cycle(&mut e);
    assert_eq!(pedal_events(&e).len(), 2, "down+up записаны");
    // Детерминированный реплей с тика 0
    let _ = e.handle_control(ControlEvent::MasterStop);
    let _ = e.handle_control(ControlEvent::MasterPlay);
    let sus = |e: &SynthEngine| e.sustain_atom().load(Ordering::Relaxed);
    assert!(!sus(&e), "педаль вверх перед реплеем");
    run(&mut e, steps(1)); // playback ~6016 < 6272: down ещё не сыгран
    assert!(!sus(&e), "до down (~0.065) педаль ещё вверх");
    run(&mut e, steps(1)); // playback ~12032 > 6272: down сыгран
    assert!(sus(&e), "реплей нажал педаль (down ~тик 6272)");
    run(&mut e, steps(1)); // playback ~18048 < 18560: ещё держится
    assert!(sus(&e), "педаль держится до записанного up");
    run(&mut e, steps(1)); // playback ~24064 > 18560: up сыгран
    assert!(!sus(&e), "реплей отпустил педаль (up ~тик 18560)");

    // Стоп реплея МЕЖДУ down и up: луп обязан сам отпустить педаль (застрявший
    // down иначе висит в атоме вечно — ноты повисают после key-release).
    let _ = e.handle_control(ControlEvent::MasterStop);
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(2)); // playback ~12032: down сыгран, до up не дошли
    assert!(sus(&e), "педаль нажата реплеем (down ~тик 6272)");
    let _ = e.handle_control(ControlEvent::MasterStop); // стоп С педалью вниз
    run(&mut e, steps(1)); // следующий тик: flush (64, 0, 255)
    assert!(!sus(&e), "стоп реплея с педалью вниз отпустил sustain");
}

/// Реплей должен ФИЗИЧЕСКИ отпускать голос: после реплеенного pedal-up
/// (up ~тик 18560) нота НЕ звучит — иначе голос висит мимо конца блока
/// (user live report 2026-12: атом переключался, голос — нет).
#[test]
fn replayed_pedal_up_releases_the_voice() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // down ~6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // key-release: голос держит педаль
    assert!(
        render_peak(&mut e, 40) > SILENCE,
        "педаль должна держать ноту после key-release"
    );
    run(&mut e, steps(2)); // ~тик 18560
    let _ = e.handle_control(ControlEvent::SetSustain { on: false }); // up ~18560
    close_one_cycle(&mut e);
    // Детерминированный реплей с тика 0
    let _ = e.handle_control(ControlEvent::MasterStop);
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(2)); // playback ~12032: down+on+off сыграны, голос под педалью
    assert!(
        render_peak(&mut e, 40) > SILENCE,
        "реплей: нота должна звучать под записанной педалью"
    );
    assert!(e.sustain_atom().load(Ordering::Relaxed), "педаль нажата реплеем");
    assert_eq!(
        note_events(&e, 60, false).len(), 1,
        "санити: ровно один on(60) в петле"
    );
    run(&mut e, steps(2)); // playback ~24064 > 18560: реплеенный up сыгран
    assert!(!e.sustain_atom().load(Ordering::Relaxed), "реплей отпустил педаль");
    // Хвост release-огибающей: голос обязан уйти в silence/release
    run(&mut e, steps(8));
    assert_eq!(
        e.dsp_sounding_voices(), 0,
        "реплеенный pedal-up НЕ отпустил голос (висит мимо T)"
    );
}

/// Overdub-реплей НЕ перезаписывает педальные события: базовый слой реплеит
/// down/up поверх записи нового слоя — количество педальных событий в петле
/// не растёт (иначе удваивалось бы на каждом проходе: apply_sustain в реплее,
/// а не set_sustain — реплей мимо record_sustain).
#[test]
fn sustain_overdub_replay_does_not_rerecord_pedal() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // down ~6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    run(&mut e, steps(2)); // ~тик 18560
    let _ = e.handle_control(ControlEvent::SetSustain { on: false }); // up ~18560
    close_one_cycle(&mut e);
    assert_eq!(pedal_events(&e).len(), 2, "база: down + up");
    // Слой поверх базы: реплей базы прокручивает down/up ПОКА пишется слой
    let _ = e.handle_control(ControlEvent::MasterOverdub);
    run(&mut e, steps(16)); // граница: Overdubbing
    run(&mut e, steps(1)); // ~тик 6272 слоя: базовый down реплеится
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 70, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 70 }); // нота слоя
    run(&mut e, steps(2)); // базовый up (~18560) реплеится поверх записи
    let _ = e.handle_control(ControlEvent::MasterOverdub); // закрыть слой
    run(&mut e, steps(16)); // граница: Playing
    assert!(matches!(e.looper.state, LooperState::Playing), "слой закрыт");
    assert_eq!(
        pedal_events(&e).len(), 2,
        "реплей педали не перезаписался в слой: {:?}",
        pedal_events(&e)
    );
    assert_eq!(note_events(&e, 70, false).len(), 1, "нота слоя записана");
}

/// Рестираи той же ноты под педалью: никаких отложенных offs — каждый off
/// ровно на СВОЁМ key-release, ничего не переезжает в pedal-up («случайных
/// длинных хвостов» по дизайну быть не может).
#[test]
fn sustain_no_defer_no_hang() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    let _ = e.handle_control(ControlEvent::SetSustain { on: true });
    for _ in 0..3 {
        e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
        e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // off сразу
        run(&mut e, steps(1)); // рестирай через шаг (~6016 тиков)
    }
    let _ = e.handle_control(ControlEvent::SetSustain { on: false }); // up ~24320
    close_one_cycle(&mut e);
    let ons = note_events(&e, 60, false);
    assert_eq!(ons.len(), 3, "3 рестирая = 3 ons: {:?}", ons);
    let offs: Vec<f32> = note_events(&e, 60, true).iter().map(|(p, _)| *p).collect();
    assert_eq!(offs.len(), 3, "ровно 3 offs — по одному на key-release: {:?}", offs);
    for (i, p) in offs.iter().enumerate() {
        let expect = (6272 + 6016 * i as i64) as f32 / 96000.0;
        assert!(
            (p - expect).abs() < 0.02,
            "off #{i} на своём key-release (~{expect:.4}): {p:.4}"
        );
    }
    assert_eq!(pedal_events(&e).len(), 2, "педальная дорожка не разрослась");
}

/// TC2 (регрессионный замок): педаль отпущена ДО key-release — off пишется
/// немедленно в момент note-off (~0.128), педальные события вниз/вверх
/// записываются и не мешают нотам.
#[test]
fn sustain_off_before_key_release_immediate() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // down @6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 62, velocity: 100 });
    let _ = e.handle_control(ControlEvent::SetSustain { on: false }); // up @6272
    run(&mut e, steps(1)); // key-release ~тик 12288 (позиция ~0.128)
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 62 });
    close_one_cycle(&mut e);
    let offs = note_events(&e, 62, true);
    assert_eq!(offs.len(), 1, "ровно один off");
    assert!(
        offs[0].0 > 0.09 && offs[0].0 < 0.17,
        "off при key-release (~0.128): {}", offs[0].0
    );
}

/// TC3 (лок на sane-стоп): педаль внизу посреди захвата, MasterStop — без
/// паники, петля вменяемая (обрезана до записанных циклов, нота + off живы,
/// off на key-release, ничего не теряется и не дописывается на стопе).
#[test]
fn sustain_master_stop_sane() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    run(&mut e, steps(1)); // ~тик 6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // down
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // off @6272
    let _ = e.handle_control(ControlEvent::MasterStop); // посреди захвата
    assert!(matches!(e.looper.state, LooperState::Idle), "стоп = Idle");
    assert!(
        (e.looper.loop_len_ticks() as i64 - 96000).abs() <= 64,
        "петля обрезана до 1 цикла: {}", e.looper.loop_len_ticks()
    );
    let ons = note_events(&e, 60, false);
    assert!(!ons.is_empty(), "нота цикла 1 сохранена");
    let offs = note_events(&e, 60, true);
    assert_eq!(offs.len(), 1, "off не потерян при стопе: {:?}", offs);
    assert!(
        offs[0].0 < 0.2,
        "off на key-release (~0.065), не потерян: {}", offs[0].0
    );
    assert_eq!(pedal_events(&e).len(), 1, "pedal-down записан, up-мусора нет");
}

/// TC4 (регрессионный замок): pedal up/down БЕЗ записи — set_sustain ведёт
/// себя как раньше: без паники, лупер не тронут.
#[test]
fn sustain_not_recording_untouched() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetSustain { on: true });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 55, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 55 });
    run(&mut e, steps(2));
    let _ = e.handle_control(ControlEvent::SetSustain { on: false });
    run(&mut e, steps(2));
    assert!(matches!(e.looper.state, LooperState::Idle));
    assert_eq!(e.looper.len(), 0, "без захвата лупер пуст");
}

/// TC10 (регрессионный замок): парт с sustain_enabled=false — off пишется
/// НЕМЕДЛЕННО при key-release (~0.065): дизайн без defer делает это
/// тривиально, лок остаётся на будущее.
#[test]
fn sustain_part_disabled_records_immediately() {
    let mut e = engine();
    capture_at_boundary(&mut e);
    let _ = e.handle_control(ControlEvent::SetPartSustain { part: 0, on: false });
    run(&mut e, steps(1)); // ~тик 6272
    let _ = e.handle_control(ControlEvent::SetSustain { on: true }); // педаль глобально внизу
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 63, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 63 }); // key-release: сразу
    run(&mut e, steps(3)); // pedal-UP ~тик 24320
    let _ = e.handle_control(ControlEvent::SetSustain { on: false });
    close_one_cycle(&mut e);
    let offs = note_events(&e, 63, true);
    assert_eq!(offs.len(), 1, "один off");
    assert!(
        offs[0].0 > 0.03 && offs[0].0 < 0.12,
        "парт без sustain: off при key-release (~0.065), НЕ в pedal-up: {}", offs[0].0
    );
}

/// Слоёный сетап: пары 0 и 2 включены на одном диапазоне — note-on
/// записывается в ОБА парта, looper active_notes[60] хранит ПОСЛЕДНИЙ
/// (part 2). Off (пишется при key-release) принадлежит держателю ноты (2) —
/// иначе guard looper.record_event его отбросил бы и нота зависала бы на
/// каждом проходе петли.
#[test]
fn sustain_layered_holder_off_recorded() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 2, enabled: true });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // граница: захват
    run(&mut e, steps(1)); // ~тик 6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 }); // пары 0+2, holder = 2
    let _ = e.handle_control(ControlEvent::SetSustain { on: true });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // key-release: сразу
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::SetSustain { on: false });
    close_one_cycle(&mut e);
    let disp = e.looper.display();
    let disp = disp.lock().unwrap();
    let offs: Vec<_> = disp.events.iter()
        .filter(|ev| ev.note == 60 && ev.velocity == 0)
        .collect();
    assert_eq!(offs.len(), 1, "ровно один off в петле: {:?}", offs.iter().map(|ev| (ev.part_id, ev.position)).collect::<Vec<_>>());
    assert_eq!(
        offs[0].part_id, 2,
        "off принадлежит держателю ноты (последний прозвучавший парт)"
    );
}

/// Сплит: part0 = 0..60, part1 = 61..127. Нота 60 звучит ТОЛЬКО в part0
/// (part1 вне диапазона, route_note_on не прозвучал — active_notes[60] = 0).
/// Off при key-release пишется с part_id держателя (0).
#[test]
fn sustain_split_holder_off_recorded() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 1, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartRange { part: 0, min_note: 0, max_note: 60 });
    let _ = e.handle_control(ControlEvent::SetPartRange { part: 1, min_note: 61, max_note: 127 });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    run(&mut e, steps(3));
    let _ = e.handle_control(ControlEvent::MasterRecord); // arm
    run(&mut e, steps(13)); // граница: захват
    run(&mut e, steps(1)); // ~тик 6272
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 }); // holder = part 0
    let _ = e.handle_control(ControlEvent::SetSustain { on: true });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // key-release: сразу
    run(&mut e, steps(3)); // pedal-UP ~тик 24320
    let _ = e.handle_control(ControlEvent::SetSustain { on: false });
    close_one_cycle(&mut e);
    let disp = e.looper.display();
    let disp = disp.lock().unwrap();
    let offs: Vec<_> = disp.events.iter()
        .filter(|ev| ev.note == 60 && ev.velocity == 0)
        .collect();
    assert_eq!(offs.len(), 1, "ровно один off в петле: {:?}", offs.iter().map(|ev| (ev.part_id, ev.position)).collect::<Vec<_>>());
    assert_eq!(
        offs[0].part_id, 0,
        "off принадлежит держателю ноты (единственный парт в диапазоне)"
    );
}

//! TECHDEBT #32: the looper stores the EFFECTIVE (sounded) pitch — raw note
//! plus the part's transpose at record time — and replay dispatch
//! de-compensates the part's CURRENT transpose before routing. Net effect:
//! octave shifts (footswitch CC82/83, SetPartTranspose) after recording move
//! only live playing, never the already-recorded loop.

use mini_midi_synth::preset;
use mini_midi_synth::synth::{ControlEvent, MidiEvent, SynthEngine, BLOCK_SIZE};

const SR: f32 = 48_000.0;
const ONE_BAR_TICKS: u32 = (60.0 / 120.0 * 4.0 * SR) as u32; // bars=1 @120bpm 4/4 = 2 s

fn engine() -> SynthEngine {
    let patches = preset::load_all_patches();
    let mut patch = patches
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("init"))
        .or_else(|| patches.first())
        .expect("factory presets are compiled in")
        .clone();
    // Short release so each loop pass's tail dies before the next onset
    // (same trick as looper_timing).
    patch.params.insert("amp_release".into(), 0.02);
    let mut e = SynthEngine::new(SR);
    e.set_patches(patches);
    let spent = e.handle_control(ControlEvent::load_patch_from(0, &patch));
    drop(spent);
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartVolume { part: 0, volume: 1.0 });
    let _ = e.handle_control(ControlEvent::LooperSetBars { bars: 1 });
    e
}

fn tick_secs(e: &mut SynthEngine, secs: f32) {
    let mut l = [0f32; BLOCK_SIZE];
    let mut r = [0f32; BLOCK_SIZE];
    for _ in 0..(secs * SR) as usize / BLOCK_SIZE {
        e.tick_block(&mut l, &mut r);
    }
}

fn capture(e: &mut SynthEngine, secs: f32) -> Vec<f32> {
    let mut l = [0f32; BLOCK_SIZE];
    let mut r = [0f32; BLOCK_SIZE];
    let mut out = Vec::new();
    for _ in 0..(secs * SR) as usize / BLOCK_SIZE {
        e.tick_block(&mut l, &mut r);
        out.extend_from_slice(&l);
    }
    out
}

/// Record one note: looper record -> NoteOn -> hold `hold` s -> NoteOff ->
/// stop record -> restart playback from tick 0.
fn record_note(e: &mut SynthEngine, note: u8) {
    let _ = e.handle_control(ControlEvent::LooperRecord);
    e.handle_event(MidiEvent::NoteOn { channel: 0, note, velocity: 127 });
    tick_secs(e, 0.15);
    e.handle_event(MidiEvent::NoteOff { channel: 0, note });
    tick_secs(e, 0.05);
    let _ = e.handle_control(ControlEvent::LooperStopRecord);
    // Playing continues mid-loop; stop+start to replay from tick 0.
    let _ = e.handle_control(ControlEvent::LooperTogglePlay);
    let _ = e.handle_control(ControlEvent::LooperTogglePlay);
}

fn note_hz(n: u8) -> f32 {
    440.0 * 2f32.powf((n as f32 - 69.0) / 12.0)
}

/// Normalized autocorrelation pitch estimate (test-only allocs are fine).
/// Returns the fundamental: the SMALLEST lag whose correlation is within
/// 10% of the best (the global best may sit at a multiple of the period).
fn fundamental_hz(samples: &[f32]) -> f32 {
    let n = samples.len();
    let mut rs = Vec::new();
    let mut best_r = 0.0f64;
    for lag in 60..700 {
        if lag >= n { break; }
        let (mut num, mut da, mut db) = (0.0f64, 0.0f64, 0.0f64);
        for i in 0..n - lag {
            let a = samples[i] as f64;
            let b = samples[i + lag] as f64;
            num += a * b;
            da += a * a;
            db += b * b;
        }
        let r = num / ((da * db).sqrt() + 1e-20);
        rs.push((lag, r));
        if r > best_r { best_r = r; }
    }
    let best_lag = rs
        .iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .map(|&(l, _)| l)
        .expect("lag 60..700 non-empty for a 4096-sample window");
    // The global best may sit at a multiple of the true period (sub-harmonic
    // peaks reach r≈1.0 here): divide down while the candidate period still
    // correlates nearly as well.
    let mut period = best_lag;
    for k in (2..=4).rev() {
        let cand = (best_lag as f32 / k as f32).round() as usize;
        if cand < 60 { continue; }
        let near = |l: usize| (l as i32 - cand as i32).abs() <= 1;
        let r = rs.iter().filter(|&&(l, _)| near(l)).map(|&(_, r)| r)
            .fold(0.0f64, f64::max);
        if r >= best_r * 0.85 { period = cand; }
    }
    SR / period as f32
}

/// Find first onset in the capture and estimate the pitch of the sustained
/// window right after it (skips the attack transient).
fn pitch_after_onset(samples: &[f32]) -> f32 {
    let onset = samples
        .iter()
        .position(|&s| s.abs() > 5e-3)
        .expect("note never sounded");
    let start = (onset + 1500).min(samples.len().saturating_sub(4096));
    fundamental_hz(&samples[start..start + 4096])
}

fn assert_pitch(est: f32, note: u8) {
    let want = note_hz(note);
    assert!(
        (est - want).abs() < want * 0.06,
        "estimated {est:.1} Hz, expected note {note} = {want:.1} Hz"
    );
}

/// Requirement: recorded notes play at their RECORDED (sounded) pitch.
/// Note 60 played at transpose −12 (sounds 48) must still sound 48 after
/// the octave shift back to 0 — the old behavior replayed it as 60.
#[test]
fn octave_shift_after_record_does_not_shift_loop() {
    let mut e = engine();
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: -12 });
    record_note(&mut e, 60);
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: 0 });

    let samples = capture(&mut e, ONE_BAR_TICKS as f32 / SR + 0.2);
    assert_pitch(pitch_after_onset(&samples), 48);
}

/// Baseline for the detector: transpose 0 at both record and replay means
/// the loop sounds the pressed key itself (60). Proves the pitch estimator
/// distinguishes the octave above.
#[test]
fn replay_without_transpose_sounds_pressed_key() {
    let mut e = engine();
    record_note(&mut e, 60);

    let samples = capture(&mut e, ONE_BAR_TICKS as f32 / SR + 0.2);
    assert_pitch(pitch_after_onset(&samples), 60);
}

/// Requirement: transpose changes MID-replay keep the loop pitch stable
/// (compensation is per-dispatch, not snapshot at play-start).
#[test]
fn transpose_change_mid_replay_keeps_loop_pitch() {
    let mut e = engine();
    record_note(&mut e, 60);

    // First pass at transpose 0: sounds 60.
    let pass1 = capture(&mut e, 1.0);
    assert_pitch(pitch_after_onset(&pass1), 60);

    // Shift the octave while the loop keeps playing: still 60.
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: -12 });
    let pass2 = capture(&mut e, ONE_BAR_TICKS as f32 / SR);
    assert_pitch(pitch_after_onset(&pass2), 60);
}

/// Requirement (юзер, live report): a transpose change BETWEEN a replayed
/// note's on and off must not orphan the voice — the off must dispatch the
/// SAME raw pitch its on did (stable per held note), otherwise the note
/// hangs after the key is released. The sounding pitch of the held note
/// drifting with the change is part-internal transpose (DAW canon).
#[test]
fn octave_change_mid_note_no_hang() {
    let mut e = engine();
    record_note(&mut e, 60); // eff 60, on at loop tick 0, off at ~0.15 s

    // Replay pass starts at T=-12: on dispatches raw' = 60 - (-12) = 72.
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: -12 });
    let mut l = [0f32; BLOCK_SIZE];
    let mut r = [0f32; BLOCK_SIZE];
    let mut blocks = 0;
    while blocks < 100 {
        e.tick_block(&mut l, &mut r);
        blocks += 1;
        if l.iter().any(|&s| s.abs() > 5e-3) { break; }
    }
    assert!(blocks < 100, "replayed note never sounded");
    // MID-HELD (the off sits ~0.15 s into the pass): shift the octave back.
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: 0 });
    // Without the stable-dispatch map the off recomputes raw'' = 60,
    // misses the voice (src_note 72) and it hangs forever.
    let tail = capture(&mut e, 1.5);
    let late = &tail[(0.4 * SR) as usize..]; // skip the release tail
    let peak = late.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
    assert!(
        peak < 2e-3,
        "held voice must release on its off after a mid-note octave change (hang), peak {peak}"
    );
}

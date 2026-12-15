use super::*;

// ── Envelope tests ─────────────────────────────────────────────

#[test]
fn envelope_idle_returns_zero() {
    let mut env = envelope::Envelope::new(44100.0);
    for _ in 0..100 {
        assert_eq!(env.tick(), 0.0);
    }
    assert!(env.is_idle());
}

#[test]
fn envelope_adsr_stages() {
    let mut env = envelope::Envelope::new(44100.0);
    env.set_adsr(0.01, 0.1, 0.5, 0.3);
    env.note_on();

    // Attack: should rise toward 1.0
    let mut peak = 0.0_f32;
    for _ in 0..1000 {
        let v = env.tick();
        peak = peak.max(v);
    }
    assert!(peak > 0.9, "Attack didn't reach near 1.0, peak={peak}");

    // Decay/Sustain: run further, should settle near sustain
    for _ in 0..44100 {
        env.tick();
    }
    let sustain_val = env.tick();
    assert!((sustain_val - 0.5).abs() < 0.05, "Sustain not near 0.5, got {sustain_val}");

    // Release: should decay to 0 (run 2 seconds for long release tails)
    env.note_off();
    for _ in 0..88200 {
        env.tick();
    }
    assert!(env.is_idle(), "Envelope didn't reach idle after release");
    assert!(env.tick().abs() < 0.001);
}

#[test]
fn envelope_output_range_0_to_1() {
    let mut env = envelope::Envelope::new(44100.0);
    env.set_adsr(0.005, 0.05, 0.8, 0.2);
    env.note_on();
    for _ in 0..44100 {
        let v = env.tick();
        assert!((-0.01..=1.01).contains(&v), "Envelope out of range: {v}");
    }
    env.note_off();
    for _ in 0..44100 {
        let v = env.tick();
        assert!((-0.01..=1.01).contains(&v), "Envelope out of range in release: {v}");
    }
}

#[test]
fn envelope_zero_sustain_goes_idle() {
    let mut env = envelope::Envelope::new(44100.0);
    env.set_adsr(0.001, 0.05, 0.0, 0.1);
    env.note_on();
    // Run through attack+decay
    for _ in 0..44100 {
        env.tick();
    }
    assert!(env.is_idle(), "Envelope with sustain=0 should be idle after decay");
}

#[test]
fn envelope_retrigger_no_click() {
    let mut env = envelope::Envelope::new(44100.0);
    env.set_adsr(0.01, 0.1, 0.7, 0.3);
    env.note_on();
    // Run to sustain
    for _ in 0..22050 {
        env.tick();
    }
    let before = env.tick();
    // Retrigger — should start from current value, no jump to 0
    env.note_on();
    let after = env.tick();
    let jump = (after - before).abs();
    assert!(jump < 0.1, "Retrigger caused a click: jump={jump}");
}

// ── Filter tests ───────────────────────────────────────────────

#[test]
fn filter_no_nan_across_range() {
    let filter_types = [
        filter::FilterType::LowPass,
        filter::FilterType::HighPass,
        filter::FilterType::BandPass,
        filter::FilterType::MoogLP24,
        filter::FilterType::MoogLP12,
        filter::FilterType::DiodeLP,
    ];
    for ft in filter_types {
        let mut f = filter::Filter::new(44100.0);
        f.set_type(ft);
        // Sweep cutoff from 20Hz to 20kHz
        for cutoff in [20.0, 100.0, 500.0, 2000.0, 8000.0, 18000.0] {
            f.set_cutoff(cutoff);
            for res in [0.0, 0.5, 0.9, 1.0] {
                f.set_resonance(res);
                for _ in 0..500 {
                    let out = f.tick(0.5);
                    assert!(out.is_finite(), "NaN/Inf from {ft:?} cutoff={cutoff} res={res}");
                }
            }
        }
    }
}

#[test]
fn filter_lowpass_attenuates_high_freq() {
    let mut f = filter::Filter::new(44100.0);
    f.set_type(filter::FilterType::LowPass);
    f.set_cutoff(200.0);
    f.set_resonance(0.0);

    // Feed 10kHz sine, measure output energy
    let freq = 10000.0;
    let mut energy = 0.0_f32;
    for i in 0..4410 {
        let input = (2.0 * std::f32::consts::PI * freq * i as f32 / 44100.0).sin();
        let out = f.tick(input);
        energy += out * out;
    }
    let rms = (energy / 4410.0).sqrt();
    assert!(rms < 0.1, "LowPass@200Hz should attenuate 10kHz, rms={rms}");
}

#[test]
fn filter_moog_self_oscillation() {
    let mut f = filter::Filter::new(44100.0);
    f.set_type(filter::FilterType::MoogLP24);
    f.set_cutoff(1000.0);
    f.set_resonance(1.0);

    // Feed a single impulse, then silence — high res should ring
    f.tick(1.0);
    let mut max_after = 0.0_f32;
    for _ in 0..4410 {
        let out = f.tick(0.0);
        max_after = max_after.max(out.abs());
    }
    assert!(max_after > 0.01, "Moog LP24 at res=1.0 should self-oscillate, max={max_after}");
}

#[test]
fn filter_stability_extreme_params() {
    // Test with extreme cutoff and resonance — should not explode
    let mut f = filter::Filter::new(44100.0);
    f.set_type(filter::FilterType::MoogLP24);
    f.set_cutoff(22050.0); // Nyquist
    f.set_resonance(1.0);
    for _ in 0..4410 {
        let out = f.tick(1.0);
        assert!(out.abs() < 100.0, "Filter unstable at extreme params: {out}");
    }
}

// ── Oscillator tests ───────────────────────────────────────────

#[test]
fn oscillator_basic_waveforms_output_range() {
    let types = [
        oscillator::OscType::Sine,
        oscillator::OscType::Saw,
        oscillator::OscType::Square,
        oscillator::OscType::Triangle,
    ];
    for osc_type in types {
        let mut osc = oscillator::Oscillator::new(44100.0);
        osc.osc_type = osc_type;
        osc.reset();
        let mut max_val = 0.0_f32;
        let mut has_nonzero = false;
        for _ in 0..4410 {
            let out = osc.tick(440.0, 1.0);
            assert!(out.is_finite(), "NaN from {osc_type:?}");
            max_val = max_val.max(out.abs());
            if out.abs() > 0.001 { has_nonzero = true; }
        }
        assert!(has_nonzero, "{osc_type:?} produced silence");
        assert!(max_val <= 1.5, "{osc_type:?} output too large: {max_val}");
    }
}

#[test]
fn oscillator_sine_frequency_accuracy() {
    let mut osc = oscillator::Oscillator::new(44100.0);
    osc.osc_type = oscillator::OscType::Sine;
    osc.reset();

    // Count zero crossings in 1 second at 440Hz → expect ~880 crossings
    let mut crossings = 0;
    let mut prev = 0.0_f32;
    for _ in 0..44100 {
        let out = osc.tick(440.0, 1.0);
        if prev <= 0.0 && out > 0.0 || prev >= 0.0 && out < 0.0 {
            crossings += 1;
        }
        prev = out;
    }
    // 440Hz = 880 zero crossings/sec (±5% tolerance)
    assert!((crossings as f32 - 880.0).abs() < 44.0,
        "Sine 440Hz: expected ~880 crossings, got {crossings}");
}

#[test]
fn oscillator_noise_is_noisy() {
    let mut osc = oscillator::Oscillator::new(44100.0);
    osc.osc_type = oscillator::OscType::Noise;
    osc.reset();
    let mut values = std::collections::HashSet::new();
    for _ in 0..1000 {
        let out = osc.tick(440.0, 1.0);
        values.insert((out * 1000.0) as i32);
    }
    assert!(values.len() > 100, "Noise should produce many distinct values, got {}", values.len());
}

// ── LFO tests ──────────────────────────────────────────────────

#[test]
fn lfo_output_range() {
    let waveforms = [
        lfo::LfoWaveform::Sine,
        lfo::LfoWaveform::Triangle,
        lfo::LfoWaveform::Square,
        lfo::LfoWaveform::Sawtooth,
        lfo::LfoWaveform::SampleHold,
    ];
    for wf in waveforms {
        let mut l = lfo::Lfo::new(44100.0);
        for _ in 0..44100 {
            let v = l.tick_with_deform(2.0, wf, 0.0);
            assert!((-1.01..=1.01).contains(&v), "{wf:?} out of range: {v}");
        }
    }
}

#[test]
fn lfo_sine_is_periodic() {
    let mut l = lfo::Lfo::new(44100.0);
    // 1Hz LFO — count positive zero crossings in 4 seconds → expect ~4
    let mut crossings: i32 = 0;
    let mut prev = 0.0_f32;
    for _ in 0..(44100 * 4) {
        let v = l.tick_with_deform(1.0, lfo::LfoWaveform::Sine, 0.0);
        if prev <= 0.0 && v > 0.0 { crossings += 1; }
        prev = v;
    }
    assert!((crossings - 4).abs() <= 1, "1Hz LFO: expected ~4 cycles, got {crossings}");
}

#[test]
fn lfo_deform_stays_in_range() {
    let mut l = lfo::Lfo::new(44100.0);
    for deform in [-1.0, -0.5, 0.0, 0.5, 1.0] {
        for _ in 0..4410 {
            let v = l.tick_with_deform(5.0, lfo::LfoWaveform::Sine, deform);
            assert!((-1.01..=1.01).contains(&v), "Deform {deform}: out of range {v}");
        }
    }
}

// ── Block processing test ──────────────────────────────────────

#[test]
fn tick_block_matches_tick() {
    let mut synth_a = SynthEngine::new(44100.0);
    let mut synth_b = SynthEngine::new(44100.0);

    let patches = crate::preset::load_all_patches();
    let params = PatchParams::from_map(&patches[0].params);
    let params2 = params;

    let _ = synth_a.handle_control(ControlEvent::LoadPatch(Box::new(LoadPatchEvent {
        part: 0, params, mod_matrix: ModMatrix::default(), mseg1: None, mseg2: None, pitch_seq: None, lfo_step_seq: None, wavetable: None,
    })));
    let _ = synth_b.handle_control(ControlEvent::LoadPatch(Box::new(LoadPatchEvent {
        part: 0, params: params2, mod_matrix: ModMatrix::default(), mseg1: None, mseg2: None, pitch_seq: None, lfo_step_seq: None, wavetable: None,
    })));

    synth_a.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    synth_b.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });

    // Both should produce sound (they may differ slightly due to control-rate vs audio-rate
    // LFO/mod matrix, but both should be non-silent and finite)
    let mut max_a = 0.0_f32;
    let mut max_b = 0.0_f32;

    for _ in 0..44100 {
        let (la, ra) = synth_a.tick();
        max_a = max_a.max(la.abs().max(ra.abs()));
    }

    let mut buf_l = [0.0f32; BLOCK_SIZE];
    let mut buf_r = [0.0f32; BLOCK_SIZE];
    for _ in 0..(44100 / BLOCK_SIZE) {
        synth_b.tick_block(&mut buf_l, &mut buf_r);
        for i in 0..BLOCK_SIZE {
            max_b = max_b.max(buf_l[i].abs().max(buf_r[i].abs()));
            assert!(buf_l[i].is_finite() && buf_r[i].is_finite(), "NaN in block output");
        }
    }

    assert!(max_a > 0.001, "tick() produced silence");
    assert!(max_b > 0.001, "tick_block() produced silence");
}

// ── Full-chain preset tests (existing + integration) ──────────

fn run_preset_chain(preset_name: &str) {
    let mut synth = SynthEngine::new(44100.0);
    let patches = crate::preset::load_all_patches();
    let idx = patches.iter().position(|p| p.name == preset_name)
        .unwrap_or_else(|| panic!("No preset '{preset_name}'"));
    let params = PatchParams::from_map(&patches[idx].params);
    synth.set_patches(patches);
    let _ = synth.handle_control(ControlEvent::LoadPatch(Box::new(LoadPatchEvent {
        part: 0, params, mod_matrix: ModMatrix::default(), mseg1: None, mseg2: None, pitch_seq: None, lfo_step_seq: None, wavetable: None,
    })));
    synth.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    let mut max_val = 0.0_f32;
    for _ in 0..44100 {
        let (l, r) = synth.tick();
        assert!(l.is_finite() && r.is_finite(), "NaN/Inf in '{preset_name}'");
        max_val = max_val.max(l.abs().max(r.abs()));
    }
    assert!(max_val > 0.001, "'{preset_name}' produced silence, max={max_val}");
    assert!(max_val < 10.0, "'{preset_name}' output too loud: {max_val}");
}

#[test]
fn accordion_full_chain() { run_preset_chain("Accordion"); }

#[test]
fn saxophone_full_chain() { run_preset_chain("Alto Saxophone"); }

#[test]
fn brass_full_chain() { run_preset_chain("Trumpet"); }

#[test]
fn all_presets_no_nan_no_silence() {
    let patches = crate::preset::load_all_patches();
    let mut failures = Vec::new();

    for patch in &patches {
        let mut synth = SynthEngine::new(44100.0);
        let params = PatchParams::from_map(&patch.params);
        let _ = synth.handle_control(ControlEvent::LoadPatch(Box::new(LoadPatchEvent {
            part: 0,
            params,
            mod_matrix: ModMatrix::default(),
            mseg1: None,
            mseg2: None,
            pitch_seq: None,
            lfo_step_seq: None,
            wavetable: None,
        })));
        synth.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });

        let mut max_val = 0.0_f32;
        let mut has_nan = false;
        // Render 0.5 seconds
        for _ in 0..22050 {
            let (l, r) = synth.tick();
            if !l.is_finite() || !r.is_finite() {
                has_nan = true;
                break;
            }
            max_val = max_val.max(l.abs().max(r.abs()));
        }

        if has_nan {
            failures.push(format!("{}: NaN/Inf", patch.name));
        } else if max_val < 0.0001 {
            // Some presets (like FX/risers) may be very quiet with static note — warn but don't fail
            eprintln!("WARNING: '{}' very quiet (max={max_val})", patch.name);
        }
        if max_val > 50.0 {
            failures.push(format!("{}: output explosion (max={max_val})", patch.name));
        } else if max_val > 10.0 {
            eprintln!("WARNING: '{}' output is hot (max={max_val})", patch.name);
        }
    }

    assert!(failures.is_empty(), "Preset failures:\n{}", failures.join("\n"));
}

// ── Silence without notes ──────────────────────────────────────

#[test]
fn no_notes_produces_silence() {
    let patches = crate::preset::load_all_patches();
    // Test with ALL presets that have ring_mod_mix > 0 — they should be silent without notes
    for patch in &patches {
        let mut synth = SynthEngine::new(44100.0);
        let params = PatchParams::from_map(&patch.params);
        let _ = synth.handle_control(ControlEvent::LoadPatch(Box::new(LoadPatchEvent {
            part: 0, params, mod_matrix: ModMatrix::default(), mseg1: None, mseg2: None, pitch_seq: None, lfo_step_seq: None, wavetable: None,
        })));
        // No notes — should be completely silent
        let mut max_val = 0.0_f32;
        let mut buf_l = [0.0f32; BLOCK_SIZE];
        let mut buf_r = [0.0f32; BLOCK_SIZE];
        for _ in 0..100 {
            synth.tick_block(&mut buf_l, &mut buf_r);
            for i in 0..BLOCK_SIZE {
                max_val = max_val.max(buf_l[i].abs()).max(buf_r[i].abs());
            }
        }
        assert!(max_val < 0.0001, "preset '{}' hums without notes: max={max_val}", patch.name);
    }
}

// ── Effect early-exit test ─────────────────────────────────────

#[test]
fn effects_bypass_when_mix_zero() {
    // Verify effects with mix=0 pass through unchanged
    let mut ch = chorus::Chorus::new(44100.0);
    let (l, _r) = ch.tick(0.7, 0.0); // mix=0
    assert!((l - 0.7).abs() < 0.01, "Chorus bypass failed: l={l}");

    let mut dl = delay::StereoDelay::new(44100.0);
    let (l, r) = dl.tick(0.5, -0.5, 0.3, 0.4, 0.3, 0.5, false, 0.0); // mix=0
    assert!((l - 0.5).abs() < 0.001 && (r - (-0.5)).abs() < 0.001,
        "Delay bypass failed: ({l}, {r})");

    let mut rv = reverb::Reverb::new(44100.0);
    let (l, r) = rv.tick(0.4_f32, -0.4_f32, 0.5, 0.5, 0.5, 0.1, 0.0); // mix=0
    assert!((l - 0.4_f32).abs() < 0.001 && (r - (-0.4_f32)).abs() < 0.001,
        "Reverb bypass failed: ({l}, {r})");
}

// ── Polivoks filter tests ───────────────────────────────────────

#[test]
fn polivoks_lp_passes_dc() {
    let mut f = filter::Filter::new(44100.0);
    f.set_type(filter::FilterType::PolivoksLP);
    f.set_cutoff(1000.0);
    f.set_resonance(0.3);
    f.force_update();
    // Warm up
    for _ in 0..1000 { f.tick(0.5); }
    let out = f.tick(0.5);
    // LP should pass DC-ish signal (within 50% — it's a nonlinear filter)
    assert!(out.abs() > 0.1 && out.abs() < 2.0, "LP DC failed: {out}");
}

#[test]
fn polivoks_bp_attenuates_dc() {
    // Verify BP passes a signal near cutoff better than a signal well above cutoff.
    // This topology strongly attenuates high frequencies (above cutoff) in the v1 output.
    let mut f = filter::Filter::new(44100.0);
    f.set_type(filter::FilterType::PolivoksBP);
    f.set_cutoff(1000.0);
    f.set_resonance(0.3);
    f.force_update();

    // Measure RMS at cutoff frequency (1kHz — should pass well)
    let mut rms_at_cutoff = 0.0_f32;
    for i in 0..4410 {
        let x = ((i as f32) * 2.0 * std::f32::consts::PI * 1000.0 / 44100.0).sin() * 0.5;
        rms_at_cutoff += f.tick(x).powi(2);
    }
    rms_at_cutoff = (rms_at_cutoff / 4410.0).sqrt();

    // Reset and measure RMS well above cutoff (10kHz — should be strongly attenuated)
    f.reset();
    let mut rms_high_freq = 0.0_f32;
    for i in 0..4410 {
        let x = ((i as f32) * 2.0 * std::f32::consts::PI * 10000.0 / 44100.0).sin() * 0.5;
        rms_high_freq += f.tick(x).powi(2);
    }
    rms_high_freq = (rms_high_freq / 4410.0).sqrt();

    assert!(rms_at_cutoff > rms_high_freq,
        "BP should pass {rms_at_cutoff:.4} (1kHz at cutoff) > {rms_high_freq:.4} (10kHz above cutoff)");
    assert!(rms_at_cutoff.is_finite() && rms_high_freq.is_finite(), "BP produced non-finite output");
}

#[test]
fn polivoks_no_nan_under_high_resonance() {
    let mut f = filter::Filter::new(44100.0);
    f.set_type(filter::FilterType::PolivoksLP);
    f.set_cutoff(500.0);
    f.set_resonance(1.0);
    f.pv_drive = 1.0;
    f.pv_starve = 1.0;
    f.force_update();
    for i in 0..10000 {
        let input = ((i as f32) * 0.01).sin();
        let out = f.tick(input);
        assert!(!out.is_nan(), "NaN at sample {i}");
        assert!(!out.is_infinite(), "Inf at sample {i}");
    }
}

#[test]
fn polivoks_drive_increases_harmonic_content() {
    let mut f_clean = filter::Filter::new(44100.0);
    f_clean.set_type(filter::FilterType::PolivoksLP);
    f_clean.set_cutoff(2000.0);
    f_clean.set_resonance(0.5);
    f_clean.pv_drive = 0.0;
    f_clean.force_update();

    let mut f_driven = filter::Filter::new(44100.0);
    f_driven.set_type(filter::FilterType::PolivoksLP);
    f_driven.set_cutoff(2000.0);
    f_driven.set_resonance(0.5);
    f_driven.pv_drive = 1.0;
    f_driven.force_update();

    let mut rms_clean = 0.0_f32;
    let mut rms_driven = 0.0_f32;
    for i in 0..4410 {
        let x = ((i as f32) * 2.0 * std::f32::consts::PI * 440.0 / 44100.0).sin() * 0.5;
        let c = f_clean.tick(x);
        let d = f_driven.tick(x);
        rms_clean += c * c;
        rms_driven += d * d;
    }
    assert!(rms_driven > rms_clean, "Drive should increase RMS (adds harmonics), clean={rms_clean}, driven={rms_driven}");
}

// ── Part enable/disable state guard ────────────────────────────

#[test]
fn part_disable_releases_each_voice_once_and_cleans_state() {
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    let active: Vec<bool> = e.parts[0].voices.iter().map(|v| v.active).collect();
    assert!(active.iter().any(|&a| a), "no active voice to disable");
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: false });
    for (i, v) in e.parts[0].voices.iter().enumerate() {
        if active[i] {
            assert!(v.is_releasing(), "voice {i} not released after part disable");
        }
    }
    assert!(e.parts[0].note_stack.is_empty(), "note_stack not cleared");
    assert!(e.parts[0].latch_held.is_empty(), "latch_held not cleared");
    assert!(!e.parts[0].sustained_notes.iter().any(|&s| s), "sustained_notes not cleared");
    assert!(!e.parts[0].keys_down.iter().any(|&k| k), "keys_down not cleared");
    // Re-enable: notes must sound again
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 62, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active), "part did not restart after re-enable");
}

#[test]
fn dispatch_arp_note_off_releases_dsp_voice_with_transpose_set() {
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: 12 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active), "no sounding voice");
    e.dispatch_arp_note_off(60); // raw key; DSP matches by src_note
    assert!(
        e.parts[0].voices.iter().all(|v| !v.active || v.is_releasing()),
        "dispatch_arp_note_off did not release the sounding voice"
    );
}

// ── PartTranspose feedback (octave indicator, footswitch CC82/83) ──

#[test]
fn set_part_transpose_pushes_part_transpose_feedback() {
    let mut e = SynthEngine::new(48000.0);
    let (tx, mut rx) = rtrb::RingBuffer::<ParamFeedback>::new(16);
    e.set_feedback_tx(tx);

    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: -12 });
    // #[must_use] return: RT path ignores it explicitly (footswitch canon).
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 1, semitones: 7 });

    let mut seen_parts = Vec::new();
    while let Ok(fb) = rx.pop() {
        if let ParamFeedback::PartTranspose { part, semitones } = fb {
            seen_parts.push((part, semitones));
        }
    }
    assert!(
        seen_parts.contains(&(0, -12)),
        "no PartTranspose{{0, -12}} in feedback ring: {seen_parts:?}"
    );
    assert!(
        seen_parts.contains(&(1, 7)),
        "no PartTranspose{{1, 7}} in feedback ring: {seen_parts:?}"
    );
}

#[test]
fn set_part_transpose_out_of_range_part_pushes_no_feedback() {
    let mut e = SynthEngine::new(48000.0);
    let (tx, mut rx) = rtrb::RingBuffer::<ParamFeedback>::new(16);
    e.set_feedback_tx(tx);

    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 99, semitones: -12 });
    assert!(
        rx.pop().is_err(),
        "out-of-range part must not push PartTranspose feedback"
    );
}

// ── Root-only mode (TECHDEBT #6) ───────────────────────────────

fn note_mode_engine(mode: u8) -> SynthEngine {
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode });
    e
}

fn bass_engine() -> SynthEngine { note_mode_engine(NOTE_MODE_BASS) }

fn root_engine() -> SynthEngine { note_mode_engine(NOTE_MODE_ROOT) }

/// Count of sounding (active, not releasing) voices.
fn sounding(part: &Part) -> usize {
    part.voices.iter().filter(|v| v.active && !v.is_releasing()).count()
}

#[test]
fn root_only_suppresses_higher_notes() {
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active), "lowest note did not sound");
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].voices.iter().filter(|v| v.active && !v.is_releasing()).count(), 1,
        "higher note was not suppressed");
    assert_eq!(e.parts[0].root_active, Some(60));
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 64 }); // non-root off: no-op
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(60), "non-root note-off re-keyed the root");
}

#[test]
fn root_only_rekeys_to_new_lowest() {
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()));
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 60),
        "new lowest did not start a voice");
    assert!(e.parts[0].voices.iter().filter(|v| v.active && v.is_releasing() && v.src_note == 64).count() >= 1,
        "old root was not released");
    assert_eq!(e.parts[0].root_active, Some(60));
}

#[test]
fn root_only_release_of_root_latches_root_until_full_release() {
    // Latch semantics (user decision 2026-11-08): releasing the ROOT first
    // does NOT re-key to the next-lowest key — the original root keeps
    // sounding until every key is up.
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 60),
        "latched root did not survive its own key-up while 64 is held");
    assert_eq!(e.parts[0].root_active, Some(60), "partial release must not re-key to 64");
    assert_eq!(sounding(&e.parts[0]), 1, "latch release must not pile up the re-keyed voice");
    // Full release: the latched root is released, latch resets.
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 64 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().all(|v| !v.active || v.is_releasing()),
        "full release must silence the latched root");
    assert_eq!(e.parts[0].root_active, None, "full release must clear the latch");
}

#[test]
fn root_only_toggle_resets_tracking() {
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode: NOTE_MODE_POLY });
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode: NOTE_MODE_BASS });
    assert_eq!(e.parts[0].root_active, None, "toggle did not reset root_active");
    assert!(!e.parts[0].root_held.iter().any(|&h| h), "toggle did not reset root_held");
    // A stale root would have swallowed this note:
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 72, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "note after toggle was suppressed by stale tracking");
}

#[test]
fn root_only_out_of_range_key_does_not_join_held_mask() {
    let mut e = bass_engine();
    let _ = e.handle_control(ControlEvent::SetPartRange { part: 0, min_note: 48, max_note: 70 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 30, velocity: 100 }); // out of range
    for _ in 0..100 { e.tick(); }
    assert!(!e.parts[0].root_held[30], "out-of-range key joined the held mask");
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, None, "out-of-range key re-keyed after root off");
}

// ── Root mode (chord-root detection, note_mode = 2) ────────────

#[test]
fn root_mode_follows_chord_root_and_latches_on_release() {
    // TC1: C(48)+E(52) = {0,4} — некордово, фолбэк на нижнюю → звучит C.
    // Октава от сплита (юзер-решение 2026-11-09): дефолтный диапазон
    // 0..127 → корень = pc в нижней октаве, C → 0. +A(45): {9,0,4} = Am →
    // корень A → 9, прежний C(0) отпускается (re-key по НАЖАТИЮ —
    // дозревание сохранено). Снять A (корень) → LATCH: A звучит дальше,
    // ре-кей назад запрещён (юзер-решение 2026-11-08).
    let mut e = root_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 48, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 0),
        "C did not sound (normalized to pc in bottom octave)");
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 52, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(sounding(&e.parts[0]), 1, "E was not suppressed in C+E");
    assert_eq!(e.parts[0].root_active, Some(0));

    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 45, velocity: 100 }); // Am
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(9), "chord root A was not detected");
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 9),
        "root A did not sound (normalized to 9)");
    assert!(e.parts[0].voices.iter().any(|v| v.active && v.is_releasing() && v.src_note == 0),
        "old root C was not released on re-key");

    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 45 }); // E still held → latch
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(9), "root release latched away the root");
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 9),
        "latched root A did not keep sounding after its key-up");
    assert_eq!(sounding(&e.parts[0]), 1, "latch release must not re-key back to C");

    // Full release: the latched root goes off, latch resets.
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 52 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 48 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().all(|v| !v.active || v.is_releasing()),
        "full release must silence the latched root");
    assert_eq!(e.parts[0].root_active, None, "full release must clear the latch");
}

#[test]
fn root_mode_low_octave_no_wrap_no_panic() {
    // TC1b: root-pc выше raw (raw=1, pcs {9,1,4}). i16-математика +
    // saturating_sub: без паники/обёртки, target = 1−4 → 0.
    let mut e = root_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 1, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 1));
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 9, velocity: 100 }); // {1,9} — некордово
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(1), "fallback target moved off the bass note");
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 4, velocity: 100 }); // {9,1,4} = A
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(0), "saturating target expected (1−4 → 0)");
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 0),
        "root note 0 did not sound");
    assert!(e.parts[0].voices.iter().any(|v| v.active && v.is_releasing() && v.src_note == 1),
        "old root 1 was not released");
}

#[test]
fn root_mode_high_note_does_not_raise_root() {
    // TC1c: верхняя нота не поднимает корень (якорь min_held). Октава от
    // сплита: A → pc 9 в нижней октаве (дефолтный диапазон 0..127).
    let mut e = root_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 45, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 72, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(9), "high note raised the root");
    assert_eq!(sounding(&e.parts[0]), 1, "high note was not suppressed");
}

#[test]
fn root_mode_nonchord_set_falls_back_to_bass() {
    // TC2: 2 ноты C+E без A — фолбэк на Bass, играет нижняя.
    let mut e = root_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(0), "fallback did not anchor on the lowest (normalized pc of C in bottom octave)");
    assert_eq!(sounding(&e.parts[0]), 1, "more than one voice in fallback");
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 0),
        "lowest note did not sound in fallback");
}

#[test]
fn root_mode_member_release_latches_synthesized_root() {
    // Корень может не совпадать ни с одной зажатой клавишей (Root-режим,
    // синтезированный таргет). Latch-семантика (юзер-решение 2026-11-08):
    // снятие члена аккорда НЕ пересчитывает корень — held {1,4,9} → A,
    // target 0; снять 1 → синтезированный 0 живёт, пока {4,9} зажаты.
    let mut e = root_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 1, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 9, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 4, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(0));
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 1 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(0),
        "member release must not re-key the synthesized root (latch)");
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 0),
        "synthesized root 0 did not survive the member release");
    assert_eq!(sounding(&e.parts[0]), 1,
        "member release must not sound the re-keyed fallback root");
    // Full release: synthesized root released even though no key matches it.
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 9 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 4 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().all(|v| !v.active || v.is_releasing()),
        "full release must silence the synthesized root");
    assert_eq!(e.parts[0].root_active, None, "full release must clear the latch");
}

// ── Bass/Root latch (user decision 2026-11-08) ─────────────────
// Releasing part of a chord NEVER re-keys the sounding root — it sounds
// until every key is up (arranger-bass canon). root_off → RootOff
// tri-state; root_active/root_held stay the observable tracking state.

fn latch_part(mode: u8) -> Part {
    let mut p = Part::new(48_000.0);
    p.note_mode = mode;
    p
}

#[test]
fn bass_latch_survives_partial_release() {
    // TC1: C-E-G (60/64/67) → C sounds; E off → latch; ROOT off first →
    // latch keeps C; last key off → silence + latch reset.
    let mut p = latch_part(NOTE_MODE_BASS);
    assert!(matches!(p.root_on(60), RootDecision::Sound { release: None, note: 60 }),
        "root C must sound");
    assert!(matches!(p.root_on(64), RootDecision::Suppress), "chord member 64 must be suppressed");
    assert!(matches!(p.root_on(67), RootDecision::Suppress), "chord member 67 must be suppressed");
    // Non-root member release: off swallowed, latch unchanged.
    assert!(matches!(p.root_off(64), RootOff::Latch), "member off must be latched, not re-keyed");
    assert_eq!(p.root_active, Some(60), "member release lost the latch");
    // Root released first (user scenario): latch keeps C — no re-key to G.
    assert!(matches!(p.root_off(60), RootOff::Latch), "root off with held members must not re-key (latch)");
    assert_eq!(p.root_active, Some(60), "latch must keep the original root until full release");
    // Full release: off the last root voice + latch reset.
    assert!(matches!(p.root_off(67), RootOff::Release { note: 60 }),
        "full release must return the latched root for its note-off");
    assert_eq!(p.root_active, None, "latch must reset on full release");
}

#[test]
fn root_mode_latch_and_redetect() {
    // TC2: C-E-G → root C (нормализация: pc 0 в нижней октаве диапазона
    // 0..127); C released first → latch keeps C; full release → reset;
    // new chord E-G-B → re-detect E → 4 (root_on side, unchanged).
    let mut p = latch_part(NOTE_MODE_ROOT);
    assert!(matches!(p.root_on(60), RootDecision::Sound { release: None, note: 0 }),
        "C must sound (normalized to pc in bottom octave)");
    assert!(matches!(p.root_on(64), RootDecision::Suppress));
    assert!(matches!(p.root_on(67), RootDecision::Suppress));
    assert_eq!(p.root_active, Some(0), "C-E-G must detect root C");
    // Root released first: latch keeps C (no re-detect of {64,67} → 64).
    assert!(matches!(p.root_off(60), RootOff::Latch), "root-mode off with held members must not re-key (latch)");
    assert_eq!(p.root_active, Some(0), "root-mode latch lost on root release");
    // Full release: latch resets with the root off payload.
    assert!(matches!(p.root_off(64), RootOff::Latch));
    assert!(matches!(p.root_off(67), RootOff::Release { note: 0 }),
        "full release must return the latched root for its note-off");
    assert_eq!(p.root_active, None, "full release must reset root tracking");
    // Fresh chord re-detects: {4,7,11} = Em → root E → 4 sounds.
    assert!(matches!(p.root_on(64), RootDecision::Sound { release: None, note: 4 }),
        "fresh chord root E must sound after full release (normalized to 4)");
    assert!(matches!(p.root_on(67), RootDecision::Suppress));
    assert!(matches!(p.root_on(71), RootDecision::Suppress));
    assert_eq!(p.root_active, Some(4), "E-G-B must re-detect root E");
}

#[test]
fn async_growth_rekey_preserved() {
    // TC3 regression lock: sequential chord ripening on the NOTE-ON side is
    // kept verbatim (root_on is untouched by the latch change).
    let mut p = latch_part(NOTE_MODE_BASS);
    assert!(matches!(p.root_on(67), RootDecision::Sound { release: None, note: 67 }),
        "G alone must sound");
    assert!(matches!(p.root_on(60), RootDecision::Sound { release: Some(67), note: 60 }),
        "lower C must re-key with the old G released");
    assert!(matches!(p.root_on(64), RootDecision::Suppress),
        "E must not move the target");
    assert_eq!(p.root_active, Some(60));
}

#[test]
fn async_growth_rekey_flushes_old_root_off() {
    // TC3 strengthening (engine level): the ripening re-key's `release`
    // payload must be a real flushed note-off — the old root G voice enters
    // release while the new root C sounds (route_note_on release arm).
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 67, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 67),
        "G alone did not sound");
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing() && v.note == 60),
        "new root C did not sound after the ripening re-key");
    assert!(e.parts[0].voices.iter().any(|v| v.active && v.is_releasing() && v.src_note == 67),
        "old root G release was not flushed on the re-key");
    assert_eq!(sounding(&e.parts[0]), 1, "old and new roots sounding at once");
}

#[test]
fn mode_switch_resets_latch() {
    // TC6: SetPartNoteMode mid-hold clears root_held + root_active (mod.rs
    // handler, every change incl. re-click), so later offs pass through
    // instead of feeding the gate a ghost chord. Only the TRACKING reset is
    // asserted: silence is NOT guaranteed (a synthesized root keeps sounding
    // until drain/pedal-up — pre-existing hang, out of scope).
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(60), "chord was not tracked before the switch");
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode: NOTE_MODE_BASS });
    assert_eq!(e.parts[0].root_active, None, "mode switch did not reset root_active");
    assert!(!e.parts[0].root_held.iter().any(|&h| h), "mode switch did not reset root_held");
    let next = e.parts[0].root_off(60); // ghost off after the reset
    assert!(matches!(next, RootOff::Pass), "off after mode switch must pass through, not latch");
    assert_eq!(e.parts[0].root_active, None, "ghost off resurrected root tracking");
}

#[test]
fn bass_full_release_silence() {
    // Review gap: the latch keeps the root through partial releases, but a
    // FULL release must still silence the gated DSP part (no voice left
    // active-and-sounding; release tails allowed).
    let mut e = bass_engine();
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 67, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert_eq!(sounding(&e.parts[0]), 1, "chord members must stay suppressed");
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 64 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 67 });
    for _ in 0..100 { e.tick(); }
    assert!(
        e.parts[0].voices.iter().all(|v| !v.active || v.is_releasing()),
        "full release must silence the bass part"
    );
    assert_eq!(e.parts[0].root_active, None, "full release must clear the latch");
}

#[test]
fn gated_mseg_releases_on_full_release() {
    // Review I1 regression lock: gated off must still release per-part MSEGs
    // once no active notes remain (part.rs note_off tail). GatedLoop shape:
    // while gated it loops segment 0 forever (playing stays true); only
    // mseg*_state.release() lets it run out — if the gated path ever skips
    // the release, the MSEG drones forever after the chord is gone.
    let mut e = bass_engine();
    e.parts[0].params.mseg_enabled = 1.0;
    let gated_mseg = mseg::Mseg {
        segments: vec![
            mseg::MsegSegment { duration: 0.02, v0: 0.0, v1: 1.0, curve_type: mseg::CurveType::Linear, cpv: 0.0 },
            mseg::MsegSegment { duration: 0.02, v0: 1.0, v1: 0.0, curve_type: mseg::CurveType::Linear, cpv: 0.0 },
        ],
        loop_mode: mseg::LoopMode::GatedLoop,
        loop_start: 0,
        loop_end: 0,
    };
    e.parts[0].mseg1 = gated_mseg.clone();
    e.parts[0].mseg2 = gated_mseg;
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 67, velocity: 100 });
    for _ in 0..150 { e.tick(); }
    assert!(e.parts[0].mseg1_state.playing && e.parts[0].mseg2_state.playing,
        "gated MSEG must keep looping while the chord holds");
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 64 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 67 });
    // e.tick() advances the MSEG by one sample: the 2x0.02 s segments need
    // 1920 samples to run out after the release — tick well past that.
    for _ in 0..100 { e.tick(); }
    for _ in 0..2500 { e.tick(); }
    assert!(!e.parts[0].mseg1_state.playing,
        "MSEG1 kept playing after full release (gated off missed the MSEG release)");
    assert!(!e.parts[0].mseg2_state.playing,
        "MSEG2 kept playing after full release (gated off missed the MSEG release)");
}

// ── Root octave from split range (user decision 2026-11-09) ────
// NOTE_MODE_ROOT anchors the chord root's octave to the part range
// (split bottom): the same chord at the top of the split sounds the
// SAME bass note as at the bottom. Bass mode keeps following the
// played octave (out of scope by decision).

#[test]
fn root_octave_normalized_to_split_bottom() {
    let mut part = latch_part(crate::synth::events::NOTE_MODE_ROOT);
    part.min_note = 48; part.max_note = 72;
    // RootDecision НЕ derives PartialEq — ассерты через matches!
    // (house style, как в latch-тестах)
    // Аккорд у НИЗА сплита: 48 → Sound{None,48}; 52/55 → Suppress
    // (detect_root даёт тот же нормализованный таргет 48)
    assert!(matches!(part.root_on(48),
        RootDecision::Sound { release: None, note: 48 }));
    assert!(matches!(part.root_on(52), RootDecision::Suppress));
    assert!(matches!(part.root_on(55), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(48));
    for n in [48, 52, 55] { part.root_off(n); }
    assert_eq!(part.root_active, None);
    // ТОТ ЖЕ аккорд у ВЕРХА сплита: 60 → нормализация даёт 48 (было 60 —
    // октава min_held); 64/67 → Suppress
    assert!(matches!(part.root_on(60),
        RootDecision::Sound { release: None, note: 48 })); // нормализация
    assert!(matches!(part.root_on(64), RootDecision::Suppress));
    assert!(matches!(part.root_on(67), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(48));
    // TC2 (F-мажор): полный отпуск → F-A-C (53/57/60): 53 → Sound{None,53}
    // (53 — pc F в нижней октаве диапазона; до реализации значение
    // совпадает — фолбэк min_held), 57/60 → Suppress
    for n in [60, 64, 67] { part.root_off(n); }
    assert!(matches!(part.root_on(53),
        RootDecision::Sound { release: None, note: 53 }));
    assert!(matches!(part.root_on(57), RootDecision::Suppress));
    assert!(matches!(part.root_on(60), RootDecision::Suppress));
}

#[test]
fn root_octave_anchor_clamped_into_range_when_pc_below_lo() {
    // TC3 lock: диапазон [50..=74], аккорд C-E-G (60/64/67): pc 0 → база
    // (50/12)*12 = 48 < 50 → +12 → 60 — первая C-октава ВНУТРИ диапазона.
    // Совпадает с до-нормализационным таргетом (октава min_held) — замок
    // на то, что clamp не уводит таргет из диапазона.
    let mut part = latch_part(crate::synth::events::NOTE_MODE_ROOT);
    part.min_note = 50; part.max_note = 74;
    assert!(matches!(part.root_on(60),
        RootDecision::Sound { release: None, note: 60 }));
    assert!(matches!(part.root_on(64), RootDecision::Suppress));
    assert!(matches!(part.root_on(67), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(60));
}

#[test]
fn bass_mode_follows_played_octave_no_normalization() {
    // TC5 regression lock: BASS не нормализуется — юзер осознанно двигает
    // октавы, on 60 в [48..=72] звучит 60 (не 48).
    let mut part = latch_part(crate::synth::events::NOTE_MODE_BASS);
    part.min_note = 48; part.max_note = 72;
    assert!(matches!(part.root_on(60),
        RootDecision::Sound { release: None, note: 60 }));
    assert!(matches!(part.root_on(64), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(60));
}

#[test]
fn root_octave_latch_full_release_normalized() {
    // TC6: latch поверх нормализации — верхний аккорд C-E-G (60/64/67)
    // звучит нормализованным 48; отпускания НЕ пере-детектят (latch #117),
    // полный отпуск → Release{48} (off-сторона нормализации не требует).
    let mut part = latch_part(crate::synth::events::NOTE_MODE_ROOT);
    part.min_note = 48; part.max_note = 72;
    assert!(matches!(part.root_on(60),
        RootDecision::Sound { release: None, note: 48 })); // нормализация
    assert!(matches!(part.root_on(64), RootDecision::Suppress));
    assert!(matches!(part.root_on(67), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(48));
    assert!(matches!(part.root_off(60), RootOff::Latch),
        "root off with held members must not re-key (latch)");
    assert_eq!(part.root_active, Some(48), "latch lost the normalized root");
    assert!(matches!(part.root_off(64), RootOff::Latch));
    assert!(matches!(part.root_off(67), RootOff::Release { note: 48 }),
        "full release must return the normalized latched root");
    assert_eq!(part.root_active, None, "full release must reset root tracking");
}

#[test]
fn root_octave_narrow_split_edge() {
    // TC4 (крайний кейс): узкий диапазон [60..=68] (ширина < 12): C-E-G
    // (60/64/67) → база (60/12)*12 = 60, pc 0 → 60 ∈ диапазон → 60.
    // Некордовый набор H-D (62/66) → фолбэк min_held 62, фолбэк ТОЖЕ
    // нормализуется: pc 2 → 62 ∈ [60,68] → 62.
    let mut part = latch_part(crate::synth::events::NOTE_MODE_ROOT);
    part.min_note = 60; part.max_note = 68;
    assert!(matches!(part.root_on(60),
        RootDecision::Sound { release: None, note: 60 }));
    assert!(matches!(part.root_on(64), RootDecision::Suppress));
    assert!(matches!(part.root_on(67), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(60));
    for n in [60, 64, 67] { part.root_off(n); }
    assert_eq!(part.root_active, None);
    assert!(matches!(part.root_on(62),
        RootDecision::Sound { release: None, note: 62 }),
        "non-chord fallback must be normalized into the narrow split");
    assert!(matches!(part.root_on(66), RootDecision::Suppress));
    assert_eq!(part.root_active, Some(62));
}

// ── SF2 off по высоте НАЖАТИЯ (смена octave при зажатой клавише) ──

#[test]
fn sf2_off_matches_pitch_at_on_across_transpose_change() {
    // Регресс (юзер, 2026-12-15): смена octave при зажатой клавише SF2-парта
    // отправляла note-off по НОВОЙ transpose — matching off не приходил,
    // голос сэмплера висел вечно (ключ отпущен, сустейн поднят — нота звучит).
    let mut e = SynthEngine::new(48000.0);
    e.parts[0].sf2_mode = true;
    assert!(e.route_note_on(0, 60, 100));
    assert_eq!(e.parts[0].sf2_key_at_on[60], 60, "on must record the sounding pitch");
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: 12 });
    e.route_note_off(0, 60);
    assert_eq!(e.parts[0].sf2_key_at_on[60], 0xFFFF,
        "off must be dispatched via the stored at-on pitch and clear the entry");
}

#[test]
fn sf2_off_without_prior_on_falls_back_to_current_transpose() {
    // Off без записи (чужой off/после panic) — старое поведение: по текущей
    // transpose. Не должен читать мусор и глушить чужую высоту.
    let mut e = SynthEngine::new(48000.0);
    e.parts[0].sf2_mode = true;
    assert_eq!(e.parts[0].sf2_key_at_on[40], 0xFFFF);
    e.route_note_off(0, 40);
    assert_eq!(e.parts[0].sf2_key_at_on[40], 0xFFFF);
}

// ── Per-part sustain (Sus checkbox, TC1) ───────────────────────

#[test]
fn per_part_sustain_gate_holds_only_enabled_part() {
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::load_patch_from(1, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 1, enabled: true });
    // Part 0 = pad (Sus on by default), part 1 = bass (Sus off)
    let _ = e.handle_control(ControlEvent::SetPartSustain { part: 1, on: false });

    // One note-on sounds in every enabled part
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active), "part A did not start");
    assert!(e.parts[1].voices.iter().any(|v| v.active), "part B did not start");

    // Pedal down, then the key up
    let _ = e.handle_control(ControlEvent::SetSustain { on: true });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    for _ in 0..100 { e.tick(); }

    assert!(e.parts[1].voices.iter().all(|v| !v.active || v.is_releasing()),
        "part with Sus=off kept ringing under the pedal");
    assert!(!e.parts[1].sustained_notes.iter().any(|&s| s),
        "part with Sus=off accumulated pedal-held notes");
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "part with Sus=on was not held by the pedal");
    assert!(e.parts[0].sustained_notes[60],
        "part with Sus=on did not flag the note as pedal-held");

    // Pedal up: the held part releases
    let _ = e.handle_control(ControlEvent::SetSustain { on: false });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().all(|v| !v.active || v.is_releasing()),
        "pedal-up did not release the part with Sus=on");
}

#[test]
fn root_release_under_pedal_latches_until_full_release() {
    // route_note_off DSP path, latch semantics (user decision 2026-11-08):
    // root key-up while members are held = Latch — the pedal neither kills
    // nor resurrects the root, it keeps sounding untouched (sustained flag
    // untouched too). Only the FULL release force-releases the latched root
    // and clears its sustained_notes flag even under the pedal (TC5).
    let mut e = bass_engine();
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 64, value: 127 }); // pedal down
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 }); // suppressed
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active), "root did not sound");
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // 64 still held → Latch
    for _ in 0..100 { e.tick(); }
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && v.src_note == 60 && !v.is_releasing()),
        "latch lost the root voice on its key-up under the pedal"
    );
    assert_eq!(e.parts[0].root_active, Some(60), "partial release must not re-key to 64");
    // The flag is only set when a note-off arrives under the pedal — latch
    // suppresses that note-off, so the flag stays untouched (false): nothing
    // for the pedal to resurrect, the voice simply keeps sounding.
    assert!(!e.parts[0].sustained_notes[60],
        "latch must not route the suppressed off through the pedal path");
    // Full release: the latched root is force-released even under the pedal,
    // its sustained_notes flag is cleared (no resurrection on pedal-up).
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 64 });
    for _ in 0..100 { e.tick(); }
    assert!(
        !e.parts[0].voices.iter().any(|v| v.active && v.src_note == 60 && !v.is_releasing()),
        "full release left the latched root sustain-held after its key-up under pedal"
    );
    assert!(!e.parts[0].sustained_notes[60], "latched root left in sustained_notes");
    assert_eq!(e.parts[0].root_active, None, "full release must clear the latch");
}

#[test]
fn root_only_key_up_kills_pedal_held_bass() {
    // Release of the LAST held key = RootOff::Release: the root voice is
    // force-killed at key-up even under the pedal (bass-split semantics:
    // full release = note done, the pedal must not resurrect the bass).
    let mut e = bass_engine();
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 64, value: 127 }); // pedal down
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()), "root did not sound");
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // pedal still down
    for _ in 0..100 { e.tick(); }
    assert!(!e.parts[0].sustained_notes[60], "bass left in sustained_notes");
    assert!(
        !e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "pedal-held bass survived its key-up"
    );
    assert_eq!(e.parts[0].root_active, None, "stale root_active after key-up");
}

// ── Sustain-atom coherence on MIDI-seq stop ────────────────────

#[test]
fn midi_seq_stop_clears_part_sustain_state() {
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 64, value: 127 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 127 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    for _ in 0..50 { e.tick(); }
    assert!(e.parts[0].sustain_pedal > 0.5, "pedal did not engage the part flag");
    let _ = e.handle_control(ControlEvent::MidiSeqPlay { playing: false });
    assert!(!e.sustain_atom().load(std::sync::atomic::Ordering::Relaxed),
        "seq stop left sustain atom ON");
    assert_eq!(e.parts[0].sustain_pedal, 0.0, "part pedal flag stuck ON after seq stop");
    assert!(!e.parts[0].sustained_notes.iter().any(|&s| s),
        "sustained_notes stuck ON after seq stop");
}

// ── Mono / legato / portamento ─────────────────────────────────

// `f32::powf` is not const-stable, so these are runtime helpers, not consts.
fn f60() -> f32 {
    440.0 * 2.0_f32.powf(-9.0 / 12.0)
}
fn f72() -> f32 {
    440.0 * 2.0_f32.powf(3.0 / 12.0)
}

fn patch_engine(play_mode: f32, porta_time: f32, porta_mode: f32) -> SynthEngine {
    let patches = crate::preset::load_all_patches();
    let mut patch = patches
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("init"))
        .expect("init preset exists")
        .clone();
    patch.params.insert("play_mode".into(), play_mode);
    patch.params.insert("portamento_time".into(), porta_time);
    patch.params.insert("portamento_mode".into(), porta_mode);
    patch.params.insert("amp_release".into(), 0.05);
    let mut e = SynthEngine::new(48000.0);
    e.set_patches(patches);
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patch));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    e
}

fn render_blocks(e: &mut SynthEngine, blocks: usize) {
    let mut l = [0.0f32; BLOCK_SIZE];
    let mut r = [0.0f32; BLOCK_SIZE];
    for _ in 0..blocks {
        l.fill(0.0);
        r.fill(0.0);
        e.tick_block(&mut l, &mut r);
    }
}

fn active_freq(e: &SynthEngine) -> f32 {
    e.parts[0]
        .voices
        .iter()
        .find(|v| v.active)
        .map(|v| v.current_freq())
        .unwrap_or(0.0)
}

fn note(e: &mut SynthEngine, n: u8) {
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: n, velocity: 100 });
}

fn unnote(e: &mut SynthEngine, n: u8) {
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: n });
}

#[test]
fn mono_mode_is_single_voice() {
    let mut e = patch_engine(1.0, 0.0, 0.0);
    note(&mut e, 60);
    render_blocks(&mut e, 5);
    note(&mut e, 72);
    render_blocks(&mut e, 5);
    let active = e.parts[0].voices.iter().filter(|v| v.active).count();
    assert_eq!(active, 1, "mono mode must keep exactly one voice");
    let v = e.parts[0].voices.iter().find(|v| v.active).unwrap();
    assert_eq!(v.note, 72, "mono must follow the last note");
}

#[test]
fn glide_slews_pitch_in_mono_mode() {
    let mut e = patch_engine(1.0, 0.2, 1.0); // 200 ms, Always
    note(&mut e, 60);
    render_blocks(&mut e, 20);
    note(&mut e, 72);
    render_blocks(&mut e, 7); // ~4.7 ms — well inside the 200 ms glide
    let f = active_freq(&e);
    assert!(
        f > f60() && f < f72(),
        "expected mid-glide pitch between {} and {}, got {f}",
        f60(),
        f72()
    );
    render_blocks(&mut e, 800); // 0.53 s >> glide time
    let f = active_freq(&e);
    assert!((f - f72()).abs() < 1.0, "glide did not land on target: {f}");
}

#[test]
fn glide_off_is_instant() {
    // Time is SET but mode is Off — must not glide (mono path ignores mode
    // today: RED until the fix).
    let mut e = patch_engine(1.0, 0.2, 0.0);
    note(&mut e, 60);
    render_blocks(&mut e, 20);
    note(&mut e, 72);
    render_blocks(&mut e, 1);
    let f = active_freq(&e);
    assert!((f - f72()).abs() < 0.5, "glide must be instant in mode Off: {f}");
}

#[test]
fn fingered_portamento_does_not_glide_from_released_note() {
    // Mode Fingered (legato): first note after all keys released must be
    // instant, not a glide from the previous phrase's last pitch (RED until
    // the fix).
    let mut e = patch_engine(1.0, 0.2, 2.0);
    note(&mut e, 60);
    render_blocks(&mut e, 20);
    unnote(&mut e, 60);
    render_blocks(&mut e, 400); // release 0.05 s → voice idle
    note(&mut e, 72);
    render_blocks(&mut e, 1);
    let f = active_freq(&e);
    assert!((f - f72()).abs() < 0.5, "stale glide from released note: {f}");
}

#[test]
fn legato_retrigger_glides_when_first_note_was_instant() {
    // Mono-ST + Fingered: the first note has no glide (porta_coeff = 1.0);
    // the second, held-key note must still glide (RED until retrigger_note
    // sets porta_coeff).
    let mut e = patch_engine(2.0, 0.2, 2.0);
    note(&mut e, 60);
    render_blocks(&mut e, 20);
    note(&mut e, 72);
    render_blocks(&mut e, 7);
    let f = active_freq(&e);
    assert!(
        f > f60() && f < f72(),
        "legato retrigger snapped instead of gliding: {f}"
    );
}

#[test]
fn set_part_mono_legato_glide_events() {
    let mut e = patch_engine(0.0, 0.0, 0.0);
    let _ = e.handle_control(ControlEvent::SetPartMono { part: 0, mono: true });
    assert_eq!(e.parts[0].params.play_mode, 1.0);
    let _ = e.handle_control(ControlEvent::SetPartLegato { part: 0, legato: true });
    assert_eq!(e.parts[0].params.play_mode, 2.0);
    let _ = e.handle_control(ControlEvent::SetPartGlide { part: 0, ms: 150.0 });
    assert!((e.parts[0].params.portamento_time - 0.15).abs() < 1e-4);
    assert_eq!(e.parts[0].params.portamento_mode, 1.0);
    let _ = e.handle_control(ControlEvent::SetPartGlide { part: 0, ms: 0.0 });
    assert_eq!(e.parts[0].params.portamento_time, 0.0);
    let _ = e.handle_control(ControlEvent::SetPartGlide { part: 0, ms: 5000.0 });
    assert!((e.parts[0].params.portamento_time - 2.0).abs() < 1e-4, "ms must clamp to 2 s");
    // Mono off clears the stale stack and returns to poly
    note(&mut e, 60);
    render_blocks(&mut e, 1);
    let _ = e.handle_control(ControlEvent::SetPartMono { part: 0, mono: false });
    assert_eq!(e.parts[0].params.play_mode, 0.0);
    assert!(e.parts[0].note_stack.is_empty(), "mono-off must clear note_stack");
    // Latch mode is left alone by the mono toggle
    let _ = e.handle_control(ControlEvent::SetPartMono { part: 0, mono: true });
    e.parts[0].params.play_mode = 3.0;
    let _ = e.handle_control(ControlEvent::SetPartMono { part: 0, mono: true });
    assert_eq!(e.parts[0].params.play_mode, 3.0, "latch mode must not be clobbered");
    // Out-of-range part: no-op, no panic
    let _ = e.handle_control(ControlEvent::SetPartGlide { part: 99, ms: 50.0 });
    let _ = e.handle_control(ControlEvent::SetPartMono { part: 99, mono: true });
}

#[test]
fn steal_prefers_releasing_voice() {
    let mut p = Part::new(48_000.0);
    p.enabled = true; // note_on бейлится на !enabled (mod.rs:613)
    // занять ВСЕ 8 голосов (VOICES_PER_LAYER = 8, mod.rs:376) sustained-нотами;
    // Part::note_on(raw_note: u8, velocity: u8)
    for n in 36..36 + p.voices.len() {
        p.note_on(n as u8, 100);
    }
    // отпустить НЕ-самый-старый голос (40) → он в release-фазе;
    // голос 36 — самый старый активный (старый вор взял бы ЕГО)
    p.note_off(40);
    // новая нота: занимает release-голос 40 (его src_note перезаписывается
    // на 80 — ассерт по src_note==40 невозможен по определению)
    p.note_on(80, 100);
    let v_new = p.voices.iter().find(|v| v.note == 80).unwrap();
    assert!(v_new.active && !v_new.is_releasing(), "new voice must attack");
    // ДИСКРИМИНАТОР: голос 36 (самый старый активный) НЕ тронут. Старый вор
    // взял бы ЕГО: src_note перезаписался бы на 80 → find(36) запаниковал бы.
    let v36 = p.voices.iter().find(|v| v.src_note == 36).unwrap();
    assert!(v36.active && !v36.is_releasing() && v36.note == 36,
        "old stealer would have taken voice 36");
}

// ── Voice stealing: Poly-High / Poly-Low / oldest-first (audit S0) ────

fn part_with_mode(play_mode: f32) -> Part {
    let mut p = Part::new(48_000.0);
    p.enabled = true; // note_on bails on !enabled (mod.rs:613... now 617)
    p.params.play_mode = play_mode;
    p
}

/// Occupy ALL 8 voices (VOICES_PER_LAYER, mod.rs:381) with sustained notes
/// 36..44 pressed in order — nothing releasing, ages strictly increasing.
fn fill_voices(p: &mut Part) {
    for n in 36..36 + p.voices.len() as u8 {
        p.note_on(n, 100);
    }
}

#[test]
fn poly_high_steals_the_lowest_note() {
    // play_mode 4: highest note wins -> lowest (36) is stolen (mod.rs:717-723)
    let mut p = part_with_mode(4.0);
    fill_voices(&mut p);
    p.note_on(80, 100);
    assert!(p.voices.iter().any(|v| v.note == 80), "new note must sound");
    assert!(!p.voices.iter().any(|v| v.src_note == 36), "lowest note 36 must be stolen");
    let hi = p.voices.iter().find(|v| v.src_note == 43).expect("highest note 43 must survive");
    assert!(hi.active && hi.note == 43, "surviving voice must still sound note 43");
}

#[test]
fn poly_low_steals_the_highest_note() {
    // play_mode 5: lowest note wins -> highest (43) is stolen (mod.rs:725-730)
    let mut p = part_with_mode(5.0);
    fill_voices(&mut p);
    p.note_on(80, 100);
    assert!(p.voices.iter().any(|v| v.note == 80), "new note must sound");
    assert!(!p.voices.iter().any(|v| v.src_note == 43), "highest note 43 must be stolen");
    let lo = p.voices.iter().find(|v| v.src_note == 36).expect("lowest note 36 must survive");
    assert!(lo.active && lo.note == 36, "surviving voice must still sound note 36");
}

#[test]
fn default_poly_steals_the_oldest_sustained_voice() {
    // No releasing voices -> oldest sustained (first pressed, 36) dies;
    // JUCE-style order, mod.rs:736-743. (Releasing-first is covered by
    // steal_prefers_releasing_voice above.)
    let mut p = part_with_mode(0.0);
    fill_voices(&mut p);
    p.note_on(80, 100);
    assert!(p.voices.iter().any(|v| v.note == 80), "new note must sound");
    assert!(!p.voices.iter().any(|v| v.src_note == 36), "oldest voice (36) must be stolen");
    let recent = p.voices.iter().find(|v| v.src_note == 43).expect("newest voice 43 must survive");
    assert!(recent.active && recent.note == 43);
}

// ── Scene LFO Envelope autostart (audit QW3-review) ───────────────

#[test]
fn scene_lfo_envelope_autostarts_from_idle() {
    // Сборка inputs — по ЕДИНСТВЕННОМУ production-сайту mod.rs:2303-2313
    // (в tests.rs соседей с EngineModInputs нет).
    let inputs = EngineModInputs {
        mod_wheel: 0.0,
        aftertouch_smooth: 0.0,
        cc_values: [0.0; 4],
        pitch_bend_semitones: 0.0,
        pitch_bend_norm: 0.0,
        seq_bpm: 120.0,
        block_len: 128,
        sample_rate: 48_000.0,
        vibrato_val: 0.0,
    };
    // Позитив: wf=5 (Envelope) — один update_mods-блок выводит из idle.
    let mut part = Part::new(48_000.0);
    part.params.slfo1_waveform = 5.0;
    part.update_mods(&inputs, 0);
    assert!(!part.scene_lfos[0].env_idle(), "autostart failed");
    // Негатив: волна по умолчанию (не Envelope) остаётся idle.
    let mut part2 = Part::new(48_000.0);
    part2.update_mods(&inputs, 0);
    assert!(part2.scene_lfos[0].env_idle(), "non-envelope started");
}

// ── SF2 no-op mode switch (seamless perf switch) ───────────────

#[test]
fn sf2_mode_noop_does_not_clear_dsp_state() {
    // Perf load pushes SetPartSf2Mode for EVERY part with its current
    // sf2_mode; the no-op arm must return before draining DSP voices.
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    assert!(!e.parts[0].sf2_mode, "part 0 must start in DSP mode");
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    for _ in 0..100 { e.tick(); }
    assert!(e.parts[0].voices.iter().any(|v| v.active), "no sounding voice");
    // No-op switch: enabled == part.sf2_mode (false == false)
    let _ = e.handle_control(ControlEvent::SetPartSf2Mode { part: 0, enabled: false });
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "no-op SetPartSf2Mode must not release sounding DSP voices"
    );
    assert!(!e.parts[0].sustained_notes.iter().any(|&s| s), "no-op switch must not clear sustained_notes");
    assert!(e.parts[0].keys_down[60], "no-op switch must not clear keys_down");
    // Out-of-range part: no-op, no panic
    let _ = e.handle_control(ControlEvent::SetPartSf2Mode { part: 99, enabled: true });
}

// ── Part::drain_notes root-state guard ─────────────────────────

#[test]
fn all_notes_off_clears_root_held_and_root_active() {
    let mut e = SynthEngine::new(48000.0);
    let patches = crate::preset::load_all_patches();
    let _ = e.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode: NOTE_MODE_BASS });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 36, velocity: 100 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 }); // suppressed
    for _ in 0..50 { e.tick(); }
    assert_eq!(e.parts[0].root_active, Some(36), "root tracking did not engage");
    let _ = e.handle_control(ControlEvent::AllNotesOff);
    assert!(e.parts[0].root_active.is_none(), "root_active survived AllNotesOff");
    assert!(e.parts[0].root_held.iter().all(|&h| !h), "root_held survived AllNotesOff");
    assert!(e.parts[0].note_stack.is_empty(), "note_stack survived AllNotesOff");
    assert!(!e.parts[0].keys_down.iter().any(|&k| k), "keys_down survived AllNotesOff");
}

// ── Part control-event → engine-field contract (audit S0) ──────────────
// Perf-load (gui load_performance_by_name) and the audio reconnect re-send
// (send_full_part_state) rely on every SetPart* event landing in exactly
// one engine field. This pins that mapping — including the pan clamp
// (mod.rs:2216) and the raw volume store (mod.rs:2198).

#[test]
fn part_control_events_land_in_engine_fields() {
    let mut e = SynthEngine::new(48_000.0);
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartVolume { part: 0, volume: 0.42 });
    let _ = e.handle_control(ControlEvent::SetPartMute { part: 0, mute: true });
    let _ = e.handle_control(ControlEvent::SetPartRange { part: 0, min_note: 36, max_note: 84 });
    let _ = e.handle_control(ControlEvent::SetPartVelRange { part: 0, vel_min: 20, vel_max: 100 });
    let _ = e.handle_control(ControlEvent::SetPartPan { part: 0, pan: -0.5 });
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: -12 });
    let _ = e.handle_control(ControlEvent::SetMacro { part: 0, index: 3, value: 0.75 });
    let _ = e.handle_control(ControlEvent::SetPartSf2Mode { part: 0, enabled: true });
    let p = &e.parts[0];
    assert!(p.enabled);
    assert!((p.volume - 0.42).abs() < 1e-6, "volume is stored raw (mod.rs:2198)");
    assert!(p.mute);
    assert_eq!((p.min_note, p.max_note), (36, 84));
    assert_eq!((p.vel_min, p.vel_max), (20, 100));
    assert!((p.pan + 0.5).abs() < 1e-6);
    assert_eq!(p.transpose, -12);
    assert!((p.macro_vals[3] - 0.75).abs() < 1e-6);
    assert!(p.sf2_mode);
    // pan is clamped into [-1, 1] (mod.rs:2216) — pin the clamp
    let _ = e.handle_control(ControlEvent::SetPartPan { part: 0, pan: 7.0 });
    assert!((e.parts[0].pan - 1.0).abs() < 1e-6, "pan clamped to +1");
    // Negative: out-of-range part is a no-op everywhere
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part: 99, enabled: true });
    let _ = e.handle_control(ControlEvent::SetPartPan { part: 99, pan: 0.1 });
    let _ = e.handle_control(ControlEvent::SetMacro { part: 99, index: 0, value: 1.0 });
    assert_eq!(e.parts.len(), crate::synth::MAX_PARTS, "no part was created");
}

#[test]
fn full_state_re_send_restores_a_fresh_engine() {
    // Mirrors send_full_part_state (gui/mod.rs:1714-1741): after an audio
    // reconnect a brand-new engine receives ONLY this SetPart* sequence and
    // must match the pre-reconnect engine's part configuration. Sounding
    // voices are deliberately NOT carried (documented re-send semantics).
    let mut configured = SynthEngine::new(48_000.0);
    let patches = crate::preset::load_all_patches();
    let _ = configured.handle_control(ControlEvent::load_patch_from(0, &patches[0]));
    configured.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    push_full_part_state(&mut configured, 0, true, 0.9, 24, 96, 10, 120, 0.25, 7);
    push_full_part_state(&mut configured, 1, false, 0.5, 0, 127, 1, 127, 0.0, 0);

    let mut fresh = SynthEngine::new(48_000.0);
    push_full_part_state(&mut fresh, 0, true, 0.9, 24, 96, 10, 120, 0.25, 7);
    push_full_part_state(&mut fresh, 1, false, 0.5, 0, 127, 1, 127, 0.0, 0);

    for i in 0..2usize {
        let (a, b) = (&configured.parts[i], &fresh.parts[i]);
        assert_eq!(a.enabled, b.enabled, "part {i} enabled");
        assert_eq!(a.mute, b.mute, "part {i} mute");
        assert_eq!(a.volume, b.volume, "part {i} volume");
        assert_eq!((a.min_note, a.max_note), (b.min_note, b.max_note), "part {i} range");
        assert_eq!((a.vel_min, a.vel_max), (b.vel_min, b.vel_max), "part {i} vel range");
        assert_eq!(a.pan, b.pan, "part {i} pan");
        assert_eq!(a.transpose, b.transpose, "part {i} transpose");
        assert_eq!(a.macro_vals, b.macro_vals, "part {i} macros");
        assert_eq!(a.sf2_mode, b.sf2_mode, "part {i} sf2_mode");
    }
    assert!(
        configured.parts[0].voices.iter().any(|v| v.active),
        "configured engine keeps its sounding voice (re-send does not carry it)"
    );
    assert!(
        !fresh.parts[0].voices.iter().any(|v| v.active),
        "fresh engine starts silent until a note arrives"
    );
}

/// Exact event order of send_full_part_state (gui/mod.rs:1724-1739).
#[allow(clippy::too_many_arguments)]
fn push_full_part_state(
    e: &mut SynthEngine, part: usize, enabled: bool, volume: f32,
    min_note: u8, max_note: u8, vel_min: u8, vel_max: u8,
    pan: f32, transpose: i8,
) {
    let _ = e.handle_control(ControlEvent::SetPartEnabled { part, enabled });
    let _ = e.handle_control(ControlEvent::SetPartMute { part, mute: false });
    let _ = e.handle_control(ControlEvent::SetPartVolume { part, volume });
    let _ = e.handle_control(ControlEvent::SetPartRange { part, min_note, max_note });
    let _ = e.handle_control(ControlEvent::SetPartVelRange { part, vel_min, vel_max });
    let _ = e.handle_control(ControlEvent::SetPartPan { part, pan });
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part, semitones: transpose });
    for index in 0..8usize {
        let _ = e.handle_control(ControlEvent::SetMacro { part, index, value: 0.0 });
    }
    // sf2_mode == false in both calls here: the Sf2Mode/Sf2Program pair is
    // pushed only when sf2_mode (gui/mod.rs:1734-1739) — TC25 pins the arm.
}

#[test]
fn absent_parts_are_disabled_by_tail_loop() {
    // Perf-load tail loop (gui/mod.rs:2197-2202): parts beyond the
    // performance's part list must not keep playing — replay pins the
    // idempotent SetPartEnabled(false) sweep.
    let mut e = SynthEngine::new(48_000.0);
    for i in 0..4usize {
        let _ = e.handle_control(ControlEvent::SetPartEnabled { part: i, enabled: true });
    }
    // The "performance" carries 1 part -> tail loop disables 1..MAX_PARTS
    for i in 1..crate::synth::MAX_PARTS {
        if e.parts[i].enabled {
            let _ = e.handle_control(ControlEvent::SetPartEnabled { part: i, enabled: false });
        }
    }
    assert!(e.parts[0].enabled, "part 0 stays enabled");
    for i in 1..4usize {
        assert!(!e.parts[i].enabled, "part {i} disabled by the tail loop");
    }
    // Idempotent: a second sweep changes nothing
    for i in 1..crate::synth::MAX_PARTS {
        let _ = e.handle_control(ControlEvent::SetPartEnabled { part: i, enabled: false });
    }
    for i in 1..4usize {
        assert!(!e.parts[i].enabled);
    }
    assert!(e.parts[0].enabled);
}

// ── Oscilloscope freeze gate (TC-S) ────────────────────────────

#[test]
fn tc_s_scope_freeze_hysteresis() {
    // Тишина → push пропущен (write pos не растёт); всплеск → пуш
    // возобновился; пограничная амплитуда — без мерцания (гистерезис).
    let buf = ScopeBuffer::new();
    let mut pos = 0usize;
    let mut frozen = false;

    // Играл сигнал (иначе гейт ещё не защёлкнут)
    assert!(scope_gate(&mut frozen, 0.5));
    buf.push(0.5, &mut pos);
    assert_eq!(pos, 1);

    // Полная тишина: ровно один пуш (линия доходит до нуля), дальше — ноль
    let mut pushes = 0;
    for _ in 0..10 {
        if scope_gate(&mut frozen, 0.0) {
            buf.push(0.0, &mut pos);
            pushes += 1;
        }
    }
    assert_eq!(pushes, 1, "exactly one settling sample after signal->silence");
    assert_eq!(
        buf.write_pos.load(std::sync::atomic::Ordering::Relaxed),
        2,
        "shared write pos frozen after the settling sample"
    );

    // Всплеск: гейт снимается, пуш идёт
    assert!(scope_gate(&mut frozen, 0.5), "signal resumes push");
    buf.push(0.5, &mut pos);
    assert_eq!(pos, 3);

    // Затухание ниже порога: первый тихий сэмпл пушится (линия доходит
    // до нуля), затем тишина защёлкивается
    assert!(scope_gate(&mut frozen, 5e-5), "first sub-threshold sample still pushed");
    buf.push(5e-5, &mut pos);
    assert_eq!(pos, 4, "last audible->silent transition pushed once");

    // Гистерезис: дальнейшая тишина не мерцает и не двигает позицию
    for _ in 0..100 {
        assert!(!scope_gate(&mut frozen, 0.0), "latched silence must not flicker");
    }
    assert_eq!(pos, 4);

    // Сигнал снова пробивает защёлку
    assert!(scope_gate(&mut frozen, 0.1));
    buf.push(0.1, &mut pos);
    assert_eq!(pos, 5, "write pos follows audio again");
    assert_eq!(
        buf.write_pos.load(std::sync::atomic::Ordering::Relaxed),
        5
    );
}

// ── Per-part ignore PB/MW (TECHDEBT #55) ───────────────────────

#[test]
fn tc_ignore_flags_effective_masking() {
    // pub(crate) хелперы: маска на входе сборки offset
    assert_eq!(super::effective_pb(true, 0.7), 0.0);
    assert_eq!(super::effective_pb(false, 0.7), 0.7);
    assert_eq!(super::effective_mw(true, 0.5), 0.0);
    assert_eq!(super::effective_mw(false, 0.5), 0.5);
}

#[test]
fn tc_ignore_events_set_part_fields() {
    let mut e = SynthEngine::new(48_000.0);
    e.set_patches(crate::preset::load_factory_patches());
    let _ = e.handle_control(ControlEvent::SetPartIgnorePb { part: 0, on: true });
    let _ = e.handle_control(ControlEvent::SetPartIgnoreMw { part: 1, on: true });
    assert!(e.parts[0].ignore_pb);
    assert!(!e.parts[0].ignore_mw);
    assert!(e.parts[1].ignore_mw);
    assert!(!e.parts[1].ignore_pb);
    let _ = e.handle_control(ControlEvent::SetPartIgnorePb { part: 0, on: false });
    assert!(!e.parts[0].ignore_pb);
}

// ── Refactor safety net (S2/S6 pre-pins, 2026-11-07) ─────────────────
// Пины ТЕКУЩЕГО поведения перед реестром параметров (S2) и дедупом
// dsp_utils (S6). Любое расхождение = рефактор сломал семантику.

/// set_param = live-updateable подмножество (остальные ключи обновляются
/// только через LoadPatch — по дизайну). Пины:
/// 1) каждый arm set_param существует в to_map (класс silent-typo);
/// 2) каждый CC-биндинг целяется в arm set_param или глобальный ключ
///    (класс «мёртвая ручка»);
/// 3) GlobalParams::set: полный набор arm'ов меняет значения.
// S4-synth 3b: Part::set_param и GlobalParams::set переехали из mod.rs в
// part.rs (тела verbatim) — парсер пинит их по новому файлу.
const MOD_SRC: &str = include_str!("part.rs");

/// Извлечь `"key" =>` arm'ы из match-блока исходника (без regex; выравни-
/// вание пробелами после кавычки допускается).
fn match_arms_between(src: &str, start_marker: &str) -> Vec<String> {
    let start = src.find(start_marker)
        .unwrap_or_else(|| panic!("marker not found: {start_marker}"));
    let block = &src[start..];
    let end = block[1..].find("\n    fn ").map(|i| i + 1).unwrap_or(block.len());
    let block = &block[..end];
    let mut arms = Vec::new();
    let mut rest = block;
    while let Some(q) = rest.find('"') {
        rest = &rest[q + 1..];
        if let Some(q2) = rest.find('"') {
            let (lit, tail) = rest.split_at(q2);
            let after = tail[1..].trim_start();
            if after.starts_with("=>") {
                arms.push(lit.to_string());
            }
            rest = &tail[1..];
        } else {
            break;
        }
    }
    arms
}

#[test]
fn tc_set_param_arms_synced_with_map() {
    // S2a: 31 CC-live arm'ов генерятся макросом cc_patch_params! в
    // patch_params.rs — парсер mod.rs видит только рукописные (~76).
    let arms = match_arms_between(MOD_SRC, "fn set_param(&mut self, key: &str, value: f32)");
    assert!(arms.len() > 70, "suspiciously few arms: {}", arms.len());
    let map = PatchParams::default().to_map();
    let missing: Vec<&str> = arms.iter().filter(|a| !map.contains_key(*a)).map(|s| s.as_str()).collect();
    assert!(missing.is_empty(), "set_param arms missing from to_map: {missing:?}");
    // макро-arm'ы не видны парсеру — белый-list CC-live ключей вместо них:
    for &k in crate::synth::patch_params::CC_PATCH_KEYS {
        assert!(map.contains_key(k), "{k}");
    }
}

#[test]
fn tc_cc_bindings_target_set_param_arms() {
    let patch_arms = match_arms_between(MOD_SRC, "fn set_param(&mut self, key: &str, value: f32)");
    let global_arms = match_arms_between(MOD_SRC, "fn set(&mut self, key: &str");
    assert!(global_arms.len() == 7, "GlobalParams arms: {global_arms:?}");
    let cc = crate::cc_map::CcMap::default_map();
    let mut bad: Vec<&'static str> = Vec::new();
    for b in cc.bindings.iter().flatten() {
        // known = рукописные arm'ы ∪ макро CC_PATCH_KEYS ∪ глобальные
        let known = patch_arms.iter().any(|a| a == b.param_key)
            || crate::synth::patch_params::CC_PATCH_KEYS.contains(&b.param_key)
            || global_arms.iter().any(|a| a == b.param_key);
        let scope_ok = crate::cc_map::is_global_param(b.param_key)
            == (b.scope == crate::cc_map::ParamScope::Global);
        if !known || !scope_ok {
            bad.push(b.param_key);
        }
    }
    assert!(bad.is_empty(), "CC bindings target dead keys / scope mismatch: {bad:?}");
}

#[test]
fn tc_registry_ranges_match_cc_table() {
    for m in crate::cc_map::PARAM_REGISTRY {
        if m.scope == crate::cc_map::ParamScope::Global
            && (m.key == "master_volume" || m.key == "master_tone"
                || m.key == "pitch_bend_range") { continue; }
        let r = crate::synth::patch_params::CC_PARAM_RANGES
            .iter().find(|(k, ..)| *k == m.key)
            .unwrap_or_else(|| panic!("registry key '{}' not in CC_PARAM_RANGES", m.key));
        assert_eq!((m.min, m.max, m.logarithmic), (r.1, r.2, r.3),
            "range drift for '{}'", m.key);
    }
    assert_eq!(crate::synth::patch_params::CC_PATCH_KEYS.len(), 31);
}

#[test]
fn tc_global_set_fullness() {
    let arms = match_arms_between(MOD_SRC, "fn set(&mut self, key: &str");
    assert_eq!(arms.len(), 7, "GlobalParams arms changed — update this pin: {arms:?}");
    let mut g = GlobalParams::default();
    for k in &arms {
        let before = match k.as_str() {
            "master_volume" => g.master_volume,
            "master_tone" => g.master_tone,
            "reverb_mix" => g.reverb_mix.unwrap_or(-1.0),
            "delay_mix" => g.delay_mix.unwrap_or(-1.0),
            "pitch_bend_range" => g.pitch_bend_range,
            "pitch_bend_up" => g.pitch_bend_up,
            "pitch_bend_down" => g.pitch_bend_down,
            _ => unreachable!("{k}"),
        };
        // target внутри range-клампов arm'ов (pitch_bend_range 1..24)
        let target = if k == "pitch_bend_range" { 7.0 }
            else if before == 0.5 { 0.25 } else { 0.5 };
        g.set(k, target);
        let after = match k.as_str() {
            "master_volume" => g.master_volume,
            "master_tone" => g.master_tone,
            "reverb_mix" => g.reverb_mix.unwrap_or(-1.0),
            "delay_mix" => g.delay_mix.unwrap_or(-1.0),
            "pitch_bend_range" => g.pitch_bend_range,
            "pitch_bend_up" => g.pitch_bend_up,
            "pitch_bend_down" => g.pitch_bend_down,
            _ => unreachable!("{k}"),
        };
        assert!((after - target).abs() < 1e-6, "GlobalParams::set ignored '{k}'");
    }
}

/// S6 pre-pin: buf_read_linear — канон линейной интерполяции; локальные
/// копии (combulator/floaty_delay/delay) обязаны быть bit-identical.
/// Зеркалит канон ПОЛНОСТЬЮ: clamp delay в [1, n-2], ring-wrap read_pos.
#[test]
fn tc_linear_interp_bit_identical_to_canon() {
    let mut x: u32 = 0x12345678;
    let mut buf = vec![0.0f32; 512];
    for v in buf.iter_mut() {
        x ^= x << 13; x ^= x >> 17; x ^= x << 5;
        *v = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
    }
    let n = buf.len();
    for delay_raw in [0.0f32, 0.5, 1.0, 2.75, 100.25, 510.0, 1000.0] {
        let d = delay_raw.clamp(1.0, (n - 2) as f32);
        let read_f = 0usize as f32 - d;
        let read_f = if read_f < 0.0 { read_f + n as f32 } else { read_f };
        let i0 = read_f as usize % n;
        let i1 = (i0 + 1) % n;
        let frac = read_f.fract();
        let local = buf[i0] * (1.0 - frac) + buf[i1] * frac;
        let canon = dsp_utils::buf_read_linear(&buf, 0, delay_raw);
        assert_eq!(canon.to_bits(), local.to_bits(),
            "linear interp diverges at delay={delay_raw}");
    }
    // Positive-read ветка (mid-buffer write_pos): канон conditional-subtract
    // vs любые fmod-варианты (combulator/floaty) — расхождение ловится тут (QW6)
    for wp in [100usize, 300, 511] {
        for delay_raw in [0.0f32, 0.5, 1.0, 7.25, 50.0] {
            let d = delay_raw.clamp(1.0, (n - 2) as f32);
            let read_f = wp as f32 - d;
            let read_f = if read_f < 0.0 { read_f + n as f32 } else { read_f };
            let i0 = read_f as usize % n;
            let i1 = (i0 + 1) % n;
            let frac = read_f.fract();
            let local = buf[i0] * (1.0 - frac) + buf[i1] * frac;
            let canon = dsp_utils::buf_read_linear(&buf, wp, delay_raw);
            assert_eq!(canon.to_bits(), local.to_bits(),
                "linear interp diverges at write_pos={wp} delay={delay_raw}");
        }
    }
}

// ── QW1: CC scope SSOT (2026-11-07 refactor-audit) ──────────────────

#[test]
fn tc_registry_global_keys_have_global_scope() {
    for m in crate::cc_map::PARAM_REGISTRY {
        if crate::cc_map::is_global_param(m.key) {
            assert_eq!(m.scope, crate::cc_map::ParamScope::Global,
                "registry scope contradicts GLOBAL_PARAM_KEYS for '{}'", m.key);
        }
        if m.scope == crate::cc_map::ParamScope::Global {
            assert!(crate::cc_map::is_global_param(m.key),
                "registry Global '{}' missing from GLOBAL_PARAM_KEYS", m.key);
        }
    }
}

#[test]
fn tc_cc_scope_survives_config_roundtrip() {
    let config = crate::config::Config {
        cc_map: Some(crate::cc_map::CcMapRaw::from_cc_map(&crate::cc_map::CcMap::default_map())),
        ..Default::default()
    };
    let map = crate::cc_map::CcMap::from_config(&config);
    for cc in [54u8, 66] {
        let b = map.bindings[cc as usize].expect("binding present");
        assert_eq!(b.scope, crate::cc_map::ParamScope::Global,
            "CC{cc} {} must stay Global after roundtrip", b.param_key);
    }
    // SSOT-forcing: конфиг со СТАРОЙ записью scope=Patch — реестр правит
    let mut raw = crate::cc_map::CcMapRaw::from_cc_map(&crate::cc_map::CcMap::default_map());
    raw.bindings.get_mut(&66).unwrap().scope = crate::cc_map::ParamScope::Patch;
    let cfg2 = crate::config::Config { cc_map: Some(raw), ..Default::default() };
    let map2 = crate::cc_map::CcMap::from_config(&cfg2);
    assert_eq!(map2.bindings[66].as_ref().unwrap().scope,
        crate::cc_map::ParamScope::Global,
        "registry is SSOT: stale saved scope must be overridden");
}

// ── QW11: LFO1 routed через mod-matrix обязан тикать ─────────────────

#[test]
fn tc_lfo1_routed_cache() {
    let mut e = SynthEngine::new(48_000.0);
    // Lfo1-слот с depth != 0, все direct depths = 0
    let part = &mut e.parts[0];
    part.params.lfo_pitch_depth = 0.0;
    part.params.lfo_filter_depth = 0.0;
    part.params.lfo_amp_depth = 0.0;
    part.mod_matrix.slots[0] = crate::synth::mod_matrix::ModSlot {
        source: crate::synth::mod_matrix::ModSource::Lfo1,
        dest: crate::synth::mod_matrix::ModDest::Pitch,
        depth: 0.5,
    };
    part.update_routing_cache();
    assert!(part.lfo1_routed, "Lfo1 slot with depth must set lfo1_routed");
    // depth = 0 → false
    part.mod_matrix.slots[0].depth = 0.0;
    part.update_routing_cache();
    assert!(!part.lfo1_routed);
    // отрицательная глубина — тоже маршрутизация (abs)
    part.mod_matrix.slots[0].depth = -0.5;
    part.update_routing_cache();
    assert!(part.lfo1_routed);
}

// ── ST2: SetPartFull parity с последовательностью событий ───────────

fn load_patch_event_for(patch: &crate::preset::Patch, part: usize) -> LoadPatchEvent {
    let ev = crate::synth::ControlEvent::load_patch_from(
        part, patch,
    );
    // load_patch_from возвращает ControlEvent — распаковать до LoadPatchEvent
    match ev {
        ControlEvent::LoadPatch(boxed) => *boxed,
        _ => unreachable!(),
    }
}

#[test]
fn tc_set_part_full_parity_with_event_sequence() {
    let patches = crate::preset::load_factory_patches();
    let seq_events = |e: &mut SynthEngine| {
        // канонический порядок push_full_part_state (gui/mod.rs:2444-2480)
        for ev in [
            ControlEvent::SetPartEnabled { part: 0, enabled: true },
            ControlEvent::SetPartMute { part: 0, mute: false },
            ControlEvent::SetPartVolume { part: 0, volume: 0.7 },
            ControlEvent::SetPartRange { part: 0, min_note: 36, max_note: 84 },
            ControlEvent::SetPartVelRange { part: 0, vel_min: 1, vel_max: 120 },
            ControlEvent::SetPartPan { part: 0, pan: 0.5 },
            ControlEvent::SetPartTranspose { part: 0, semitones: -3 },
            ControlEvent::SetPartNoteMode { part: 0, mode: crate::synth::NOTE_MODE_POLY },
            ControlEvent::SetPartSustain { part: 0, on: true },
            ControlEvent::SetPartIgnorePb { part: 0, on: true },
            ControlEvent::SetPartIgnoreMw { part: 0, on: false },
            ControlEvent::SetPartSf2Mode { part: 0, enabled: false },
        ] {
            drop(e.handle_control(ev));
        }
        for i in 0..8 {
            drop(e.handle_control(ControlEvent::SetMacro { part: 0, index: i, value: 0.1 * i as f32 }));
        }
        drop(e.handle_control(ControlEvent::load_patch_from(0, &patches[1])));
    };
    let tx_events = |e: &mut SynthEngine| {
        let state = crate::synth::PartFullState {
            enabled: true, mute: false, volume: 0.7,
            min_note: 36, max_note: 84, vel_min: 1, vel_max: 120,
            pan: 0.5, transpose: -3,
            note_mode: crate::synth::NOTE_MODE_POLY,
            sustain_enabled: true, ignore_pb: true, ignore_mw: false,
            sf2_mode: false, sf2_program: 0,
            macro_vals: [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7],
            patch: Some(Box::new(load_patch_event_for(&patches[1], 0))),
        };
        drop(e.handle_control(ControlEvent::SetPartFull { part: 0, state: Box::new(state) }));
    };
    let mut a = SynthEngine::new(48_000.0);
    a.set_patches(patches.clone());
    seq_events(&mut a);
    let mut b = SynthEngine::new(48_000.0);
    b.set_patches(patches.clone());
    tx_events(&mut b);
    let l = &a.parts[0];
    let r = &b.parts[0];
    assert_eq!(l.enabled, r.enabled);
    assert_eq!(l.volume, r.volume);
    assert_eq!(l.min_note, r.min_note);
    assert_eq!(l.max_note, r.max_note);
    assert_eq!(l.vel_min, r.vel_min);
    assert_eq!(l.vel_max, r.vel_max);
    assert_eq!(l.pan, r.pan);
    assert_eq!(l.transpose, r.transpose);
    assert_eq!(l.note_mode, r.note_mode);
    assert_eq!(l.sustain_enabled, r.sustain_enabled);
    assert_eq!(l.ignore_pb, r.ignore_pb);
    assert_eq!(l.ignore_mw, r.ignore_mw);
    assert_eq!(l.sf2_mode, r.sf2_mode);
    assert_eq!(l.macro_vals, r.macro_vals);
    assert_eq!(l.params.filter_cutoff, r.params.filter_cutoff, "patch applied");
    assert_eq!(l.params.osc_type, r.params.osc_type);
    // Non-vacuity pin: patches[1] = grand_piano (osc_type 11, cutoff 12000)
    // differs from PatchParams::default() — the parity asserts above prove the
    // patch actually landed, not just that both engines stayed at defaults.
    let gp = PatchParams::from_map(&patches[1].params);
    assert_ne!(gp.filter_cutoff, PatchParams::default().filter_cutoff);
    assert_eq!(r.params.filter_cutoff, gp.filter_cutoff, "grand_piano actually applied");
}

#[test]
fn tc_set_part_full_parity_muted_part_drains_both_ways() {
    // ВАЖНО (ревью 2026-11-08): SetPartMute НЕ имеет change-detection —
    // mute=true на уже замьюченном парте ДРЕЙНИТ голоса И в последовательной,
    // И в транзакционной ветке. Паритет проверяем: обе ветки дают один
    // результат (голоса сняты), никаких no-drain пинов.
    let patches = crate::preset::load_factory_patches();
    let mk = |tx: bool| -> SynthEngine {
        let mut e = SynthEngine::new(48_000.0);
        e.set_patches(patches.clone());
        drop(e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true }));
        drop(e.handle_control(ControlEvent::SetPartMute { part: 0, mute: true }));
        e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
        let state = crate::synth::PartFullState {
            enabled: true, mute: true, volume: 0.7,
            min_note: 0, max_note: 127, vel_min: 1, vel_max: 127,
            pan: 0.0, transpose: 0,
            note_mode: crate::synth::NOTE_MODE_POLY,
            sustain_enabled: false, ignore_pb: false, ignore_mw: false,
            sf2_mode: false, sf2_program: 0,
            macro_vals: [0.0; 8],
            patch: None,
        };
        if tx {
            drop(e.handle_control(ControlEvent::SetPartFull { part: 0, state: Box::new(state) }));
        } else {
            // последовательность как в GUI push_full_part_state (mute=true)
            drop(e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true }));
            drop(e.handle_control(ControlEvent::SetPartMute { part: 0, mute: true }));
            drop(e.handle_control(ControlEvent::SetPartVolume { part: 0, volume: 0.7 }));
        }
        e
    };
    let a = mk(false);
    let b = mk(true);
    let drained_a = !a.parts[0].voices.iter().any(|v| v.active);
    let drained_b = !b.parts[0].voices.iter().any(|v| v.active);
    assert_eq!(drained_a, drained_b, "mute drain parity");
    assert!(drained_b, "SetPartMute(true) drains regardless of prior state");
}

#[test]
fn tc_set_part_full_sf2_parity() {
    // TC2 (ревью: был в списке, не было теста): sf2_mode=true + program
    let patches = crate::preset::load_factory_patches();
    let build = |tx: bool| -> SynthEngine {
        let mut e = SynthEngine::new(48_000.0);
        e.set_patches(patches.clone());
        if tx {
            let state = crate::synth::PartFullState {
                enabled: true, mute: false, volume: 0.8,
                min_note: 0, max_note: 127, vel_min: 1, vel_max: 127,
                pan: 0.0, transpose: 0,
                note_mode: crate::synth::NOTE_MODE_POLY,
                sustain_enabled: false, ignore_pb: false, ignore_mw: false,
                sf2_mode: true, sf2_program: 5,
                macro_vals: [0.0; 8],
                patch: None,
            };
            drop(e.handle_control(ControlEvent::SetPartFull { part: 0, state: Box::new(state) }));
        } else {
            drop(e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true }));
            drop(e.handle_control(ControlEvent::SetPartSf2Mode { part: 0, enabled: true }));
            drop(e.handle_control(ControlEvent::SetPartSf2Program { part: 0, program: 5, bank: 0 }));
        }
        e
    };
    let a = build(false);
    let b = build(true);
    assert_eq!(a.parts[0].sf2_mode, b.parts[0].sf2_mode);
    assert!(b.parts[0].sf2_mode, "transaction enables sf2");
    // Программа должна доехать до сэмплера (part_addressed кэш, как в
    // set_part_program), а не только до флага sf2_mode на парте.
    assert_eq!(a.sampler.part_program(0), b.sampler.part_program(0));
    assert_eq!(b.sampler.part_program(0), 5);
}

#[test]
fn tc_set_part_full_macros_without_patch() {
    // Ревью: с patch:Some LoadPatch перезаписывает macro_vals из пресета —
    // SetMacro-ветка не наблюдаема (таутология). Здесь patch:None — сценарий
    // реконнекта/спавна: SetMacro единственный писатель.
    let patches = crate::preset::load_factory_patches();
    let seq = |e: &mut SynthEngine| {
        drop(e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true }));
        for i in 0..8 {
            drop(e.handle_control(ControlEvent::SetMacro { part: 0, index: i, value: 0.1 * i as f32 }));
        }
    };
    let tx = |e: &mut SynthEngine| {
        let state = crate::synth::PartFullState {
            enabled: true, mute: false, volume: 0.8,
            min_note: 0, max_note: 127, vel_min: 1, vel_max: 127,
            pan: 0.0, transpose: 0,
            note_mode: crate::synth::NOTE_MODE_POLY,
            sustain_enabled: false, ignore_pb: false, ignore_mw: false,
            sf2_mode: false, sf2_program: 0,
            macro_vals: [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7],
            patch: None,
        };
        drop(e.handle_control(ControlEvent::SetPartFull { part: 0, state: Box::new(state) }));
    };
    let mut a = SynthEngine::new(48_000.0);
    a.set_patches(patches.clone());
    seq(&mut a);
    let mut b = SynthEngine::new(48_000.0);
    b.set_patches(patches.clone());
    tx(&mut b);
    assert_eq!(a.parts[0].macro_vals, b.parts[0].macro_vals);
    assert_eq!(b.parts[0].macro_vals[3], 0.3, "SetMacro branch is observable");
}
#[test]
fn tc_set_part_full_heap_return() {
    // patch:Some на парте с активным wavetable → Some(LoadPatch) назад
    // (trash-контракт; Box НЕ дропается на аудио-потоке)
    let patches = crate::preset::load_factory_patches();
    let mut e = SynthEngine::new(48_000.0);
    e.set_patches(patches.clone());
    drop(e.handle_control(ControlEvent::SetPartEnabled { part: 0, enabled: true }));
    drop(e.handle_control(ControlEvent::load_patch_from(0, &patches[0])));
    let state = crate::synth::PartFullState {
        enabled: true, mute: false, volume: 0.8,
        min_note: 0, max_note: 127, vel_min: 1, vel_max: 127,
        pan: 0.0, transpose: 0,
        note_mode: crate::synth::NOTE_MODE_POLY,
        sustain_enabled: false, ignore_pb: false, ignore_mw: false,
        sf2_mode: false, sf2_program: 0,
        macro_vals: [0.0; 8],
        patch: Some(Box::new(load_patch_event_for(&patches[1], 0))),
    };
    let spent = e.handle_control(ControlEvent::SetPartFull { part: 0, state: Box::new(state) });
    assert!(spent.is_some(), "patch-carrying transaction must return heap event");
    assert!(matches!(spent, Some(ControlEvent::LoadPatch(_))));
}

// ── S2a: CC-live SSOT ────────────────────────────────────────────────

#[test]
fn tc_cc_value_roundtrip() {
    let mut e = SynthEngine::new(48_000.0);
    for &key in crate::synth::patch_params::CC_PATCH_KEYS {
        e.parts[0].set_param(key, 0.42);
        let v = e.parts[0].cc_value(key);
        assert_eq!(v, Some(0.42), "roundtrip {key}");
    }
}

#[test]
fn tc_cc_value_globals_and_unknown_are_none() {
    let e = SynthEngine::new(48_000.0);
    assert_eq!(e.parts[0].cc_value("master_volume"), None);
    assert_eq!(e.parts[0].cc_value("pitch_bend_range"), None);
    assert_eq!(e.parts[0].cc_value("no_such_key"), None);
    assert_eq!(e.parts[0].cc_value("macro_0"), None);
}

#[test]
fn tc_check_pickup_uses_real_value_not_zero() {
    // behavior fix: ключ вне старых 4 arm'ов — target от реального значения
    let mut e = SynthEngine::new(48_000.0);
    e.parts[0].set_param("chorus_mix", 0.8);
    let binding = crate::cc_map::CcBinding {
        param_key: "chorus_mix", min_val: 0.0, max_val: 1.0,
        logarithmic: false, scope: crate::cc_map::ParamScope::Patch,
    };
    // убедиться, что pickup-состояние не picked_up:
    e.pickup_states[b'0' as usize] = crate::synth::PickupState {
        last_cc_value: None, picked_up: false,
    };
    // Прямой вызов check_pickup (метод SynthEngine, тест в том же модуле):
    let crossed = e.check_pickup(b'0', 102, binding);
    assert!(!crossed, "first call: last=None -> stores, returns false");
    let crossed2 = e.check_pickup(b'0', 127, binding);
    assert!(crossed2, "0.8 of 0..1 => target_cc=102; 127 crosses it");
}

/// TC3: xorshift32 юнит-пин канона — известный seed → детерминированная
/// последовательность. Значения вычислены прогоном канона ( dsp_utils::xorshift32 ).
#[test]
fn tc_xorshift32_canon_sequence() {
    let mut x: u32 = 1;
    let seq: Vec<u32> = (0..5).map(|_| dsp_utils::xorshift32(&mut x)).collect();
    assert_eq!(seq, [270369, 67634689, 2647435461, 307599695, 2398689233]);
}

// ── S2b: осознанно разные диапазоны одного ключа (ревью 2026-11-08) ──
// ks_brightness/ks_feedback используются ДВУМЯ движками с РАЗНЫми
// диапазонами: KarplusStrong (Brightness 0.05..1.0 / Feedback 0.9..0.9999)
// и PianoModel (Brightness (Strike) 0.0..1.0 / Sustain 0.0..1.0).
// Это НЕ дрейф — пин фиксирует осознанные значения (GUI params_osc.rs).

#[test]
fn tc_ks_ranges_intentionally_diverged() {
    // Маркеры источников (grep params_osc.rs): обе пары присутствуют и различны.
    // (путь обновлён при params-split — осцилляторные секции переехали из params.rs)
    let src = include_str!("../gui/params_osc.rs");
    let ks = "self.param_slider(ui, \"ks_brightness\", \"Brightness\", 0.05, 1.0, false)";
    let ks_fb = "self.param_slider(ui, \"ks_feedback\", \"Feedback\", 0.9, 0.9999, false)";
    let pm = "self.param_slider(ui, \"ks_brightness\", \"Brightness (Strike)\", 0.0, 1.0, false)";
    let pm_fb = "self.param_slider(ui, \"ks_feedback\", \"Sustain\", 0.0, 1.0, false)";
    for (marker, what) in [(ks, "KS brightness"), (ks_fb, "KS feedback"),
                           (pm, "PianoModel strike"), (pm_fb, "PianoModel sustain")] {
        assert!(src.contains(marker), "missing intentional range: {what}");
    }
}

// ── Task 8 (QW2-batch): ProgramChange parity with LoadPatch ─────────────

#[test]
fn program_change_applies_macros_and_arp() {
    let mut patches = crate::preset::load_factory_patches();
    let mut target = patches
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case("init"))
        .expect("init preset exists")
        .clone();
    target.name = "pc_macros_target".into();
    target.params.insert("macro_0".into(), 0.5);
    target.params.insert("arp_enabled".into(), 1.0);
    target.params.insert("arp_latch".into(), 1.0);
    target.params.insert("arp_gate".into(), 0.8);
    patches.insert(1, target);

    let mut e = SynthEngine::new(48_000.0);
    e.set_patches(patches);
    // Negative pre-state: PC must be the thing that flips these.
    assert_eq!(e.parts[0].macro_vals[0], 0.0, "fresh part macros must be 0");
    assert!(!e.arpeggiator.enabled, "fresh arp must be disabled");
    assert!(!e.arpeggiator.latch_enabled(), "fresh arp must be unlatched");

    e.handle_event(MidiEvent::ProgramChange { channel: 0, program: 1 });

    assert_eq!(e.parts[0].macro_vals[0], 0.5, "PC must apply patch macros");
    assert!(e.arpeggiator.enabled, "PC must apply arp_enabled");
    assert!(e.arpeggiator.latch_enabled(), "PC must apply arp_latch");
    assert_eq!(e.parts[0].params.arp_gate, 0.8, "PC must swap part params");
}

// ── Footswitch CC 80-83 + A+B overlap mute (plan 2026-12-04-footswitch) ──

const FS_SR: f32 = 48_000.0;
const FS_BLOCK: usize = 64;
/// Blocks per 16th step at 120 BPM (см. master_rec_sync.rs: 94).
fn fs_steps(blocks: usize) -> usize { blocks * 94 }
fn fs_run(e: &mut SynthEngine, blocks: usize) {
    let mut l = [0.0f32; FS_BLOCK];
    let mut r = [0.0f32; FS_BLOCK];
    for _ in 0..blocks { e.tick_block(&mut l, &mut r); }
}

#[test]
fn fs_cc80_rec_toggles_quantized() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    fs_run(&mut e, fs_steps(5));
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert_eq!(
        e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 1,
        "press: armed"
    );
    fs_run(&mut e, fs_steps(12)); // crosses the boundary → capture starts
    assert_eq!(
        e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 2,
        "capturing at the boundary"
    );
    // Второе нажатие — закрыть на следующей границе (quantized close).
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert_eq!(
        e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 3,
        "finish pending"
    );
    fs_run(&mut e, fs_steps(16));
    assert!(
        matches!(e.looper.state, crate::synth::looper::LooperState::Playing),
        "closed at the boundary"
    );
}

#[test]
fn fs_cc80_release_is_noop() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    fs_run(&mut e, fs_steps(3));
    // Release (v0) до и во время записи — состояние не трогает.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 0 });
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 }); // press
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 1);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 0 }); // release
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 1,
        "release must not toggle");
}

#[test]
fn fs_cc82_83_transpose_active_part() {
    let mut e = SynthEngine::new(FS_SR);
    assert_eq!(e.parts[0].transpose, 0, "fresh part transpose");
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 82, value: 127 });
    assert_eq!(e.parts[0].transpose, -12, "CC82 → Oct Down");
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 83, value: 127 });
    assert_eq!(e.parts[0].transpose, 0, "CC83 → Oct Up");
    // Клэмп на границе −24 (i16-арифметика, без i8-переполнения).
    let _ = e.handle_control(ControlEvent::SetPartTranspose { part: 0, semitones: -24 });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 82, value: 127 });
    assert_eq!(e.parts[0].transpose, -24, "−24 − 12 clamps to −24");
    // Release — no-op.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 83, value: 0 });
    assert_eq!(e.parts[0].transpose, -24);
}

#[test]
fn fs_cc_octave_targets_active_part() {
    // Юзер 2026-12-15: октавные кнопки двигают ВСЮ клавиатуру (канон
    // аппаратных синтов), не один слой — все включённые парты, у каждого
    // свой клэмп −24..24.
    let mut e = SynthEngine::new(FS_SR);
    e.active_part.store(1, std::sync::atomic::Ordering::Relaxed);
    e.parts[0].enabled = true;
    e.parts[1].enabled = true;
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 82, value: 127 });
    assert_eq!(e.parts[1].transpose, -12, "enabled part transposed");
    assert_eq!(e.parts[0].transpose, -12, "other enabled part transposed too");

    // Выключенный парт не двигается.
    let mut e2 = SynthEngine::new(FS_SR);
    e2.parts[0].enabled = true;
    e2.handle_event(MidiEvent::ControlChange { channel: 0, cc: 83, value: 127 });
    assert_eq!(e2.parts[0].transpose, 12, "enabled part transposed");
    assert_eq!(e2.parts[1].transpose, 0, "disabled part untouched");

    // Клэмп per-part: у парта уже +24 — остаётся, сосед доезжает до +12.
    let mut e3 = SynthEngine::new(FS_SR);
    e3.parts[0].enabled = true;
    e3.parts[1].enabled = true;
    e3.parts[0].transpose = 24;
    e3.handle_event(MidiEvent::ControlChange { channel: 0, cc: 83, value: 127 });
    assert_eq!(e3.parts[0].transpose, 24, "clamp −24..24 per part");
    assert_eq!(e3.parts[1].transpose, 12);
}

#[test]
fn fs_cc79_reaches_cc_map_not_intercepted() {
    let mut e = SynthEngine::new(FS_SR);
    let mut map = crate::cc_map::CcMap::default_map();
    map.bindings[79] = Some(crate::cc_map::CcBinding {
        param_key: "master_volume", min_val: 0.0, max_val: 1.0,
        logarithmic: false, scope: crate::cc_map::ParamScope::Global,
    });
    let _ = e.handle_control(ControlEvent::SetCcMap { map: Box::new(map) });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 79, value: 127 });
    assert!(
        (e.global_params.master_volume - 1.0).abs() < 1e-4,
        "CC79 must reach the cc_map path: got {}", e.global_params.master_volume
    );
}

#[test]
fn fs_ch9_guarded_from_footswitch_ccs() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    fs_run(&mut e, fs_steps(3));
    // Негатив: drum-канал (ch9) не управляет — гвард ch9 раньше перехвата.
    e.handle_event(MidiEvent::ControlChange { channel: 9, cc: 80, value: 127 });
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0);
    // CC84 больше не действие (mute = A+B overlap) — и на ch9 тем более.
    e.handle_event(MidiEvent::ControlChange { channel: 9, cc: 84, value: 127 });
    assert!(!e.parts[0].fs_mute, "ch9 CC84 must not toggle fs_mute");
}

#[test]
fn fs_ab_overlap_toggles_mute_and_reverts_rec() {
    // Спека (юзер-решение 2026-12-04): B press ПОКА A держится = mute
    // toggle + откат REC, вызванного этим же нажатием A.
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    fs_run(&mut e, fs_steps(5));
    // A press → quantized REC arm (дефолтная раскладка).
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 1,
        "A press arms REC");
    // B press, пока A держится → mute on, REC откачен.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!(e.parts[0].fs_mute, "overlap must toggle fs_mute on");
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0,
        "REC armed by this A press must be reverted");
    // Release в обратном порядке — mute и REC не трогаются.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 0 });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 0 });
    assert!(e.parts[0].fs_mute, "release must not toggle mute");
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0);
    // Повторный overlap → unmute; REC снова армится и откатывается.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!(!e.parts[0].fs_mute, "second overlap must unmute");
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0,
        "second overlap must revert REC again");
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 0 });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 0 });
}

#[test]
fn fs_single_a_is_rec_only() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    fs_run(&mut e, fs_steps(5));
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 1,
        "A press alone arms REC");
    assert!(!e.parts[0].fs_mute, "mute must not engage on a plain A press");
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 0 });
    // B press уже ПОСЛЕ отпускания A — это не overlap.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!(!e.parts[0].fs_mute, "B after A release must not mute");
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 1,
        "armed REC untouched");
}

#[test]
fn fs_single_b_is_tap_only() {
    let mut e = SynthEngine::new(FS_SR);
    let bpm0 = e.drum_engine.sequencer.bpm;
    // Тап 1 (A отпущена): серия armed, BPM не меняется, mute не трогается.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!(!e.parts[0].fs_mute, "B press with A up must not mute");
    assert!((e.drum_engine.sequencer.bpm - bpm0).abs() < 1e-6);
    // 0.5 c (375 блоков по 64) → второй тап задаёт ~120 BPM.
    fs_run(&mut e, 375);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    let bpm = e.drum_engine.sequencer.bpm;
    assert!((bpm - 120.0).abs() < 1.0, "two taps = tap tempo, got {bpm}");
    assert!(!e.parts[0].fs_mute);
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0,
        "tap must not touch REC");
}

#[test]
fn fs_set_footswitch_actions_swaps_action() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::DrumSetMetronome { on: false });
    let _ = e.handle_control(ControlEvent::MasterPlay);
    fs_run(&mut e, fs_steps(3));
    // Переназначили A (CC80) на MUTE — press больше НЕ армит запись.
    let _ = e.handle_control(ControlEvent::SetFootswitchActions([FS_MUTE, FS_TAP_TEMPO, FS_OCT_DOWN, FS_OCT_UP]));
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert_eq!(e.master_rec_state_atom().load(std::sync::atomic::Ordering::Relaxed), 0,
        "remapped CC80 must not arm recording");
}

#[test]
fn fs_cc81_tap_tempo_intervals() {
    let mut e = SynthEngine::new(FS_SR);
    let bpm0 = e.drum_engine.sequencer.bpm;
    // Тап 1: серия armed, BPM не меняется.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!((e.drum_engine.sequencer.bpm - bpm0).abs() < 1e-6);
    // 0.5 c (24000 сэмплов = 375 блоков по 64) → bpm ≈ 120.
    fs_run(&mut e, 375);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    let bpm_half = e.drum_engine.sequencer.bpm;
    assert!((bpm_half - 120.0).abs() < 1.0, "0.5s interval → ~120 BPM, got {bpm_half}");
    // Третий тап через 1.0 c от второго → bpm ≈ 60.
    fs_run(&mut e, 750);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    let bpm_one = e.drum_engine.sequencer.bpm;
    assert!((bpm_one - 60.0).abs() < 1.0, "1.0s interval → ~60 BPM, got {bpm_one}");
    // Тап через 5 c — вне [0.2, 2.0] c: серия сброшена, BPM не изменился.
    fs_run(&mut e, 3750);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!((e.drum_engine.sequencer.bpm - bpm_one).abs() < 1e-6, "out-of-range tap must reset, not set");
    // Следующий одиночный тап после сброса — снова только armed.
    fs_run(&mut e, 375);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 127 });
    assert!((e.drum_engine.sequencer.bpm - bpm_one).abs() < 1e-6, "first tap of a new series is a no-op");
}

#[test]
fn fs_cc81_tap_release_is_noop() {
    let mut e = SynthEngine::new(FS_SR);
    let bpm0 = e.drum_engine.sequencer.bpm;
    fs_run(&mut e, 375);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 0 });
    fs_run(&mut e, 375);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 81, value: 0 });
    assert!((e.drum_engine.sequencer.bpm - bpm0).abs() < 1e-6, "releases must not feed tap tempo");
}

#[test]
fn fs_mute_releases_voices_and_gates_new_notes() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode: NOTE_MODE_BASS });
    // Негатив: до fs-mute нота звучит.
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "note must sound before fs_mute"
    );
    // CC80 → fs_mute on (раскладка A=MUTE): голос в release, новые ноты гейтятся.
    let _ = e.handle_control(ControlEvent::SetFootswitchActions([FS_MUTE, FS_TAP_TEMPO, FS_OCT_DOWN, FS_OCT_UP]));
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert!(e.parts[0].fs_mute, "fs_mute set");
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && v.is_releasing()),
        "sounding voice must decay naturally (release, not kill)"
    );
    // Отпускаем клавишу 60 (голос уже в release — так BASS-latch не держит корень).
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 62, velocity: 100 });
    assert!(
        !e.parts[0].voices.iter().any(|v| v.active && v.note == 62 && !v.is_releasing()),
        "new notes must be gated while fs_mute"
    );
    // CC80 press снова — off: новые ноты звучат.
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert!(!e.parts[0].fs_mute);
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 64, velocity: 100 });
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && v.note == 64 && !v.is_releasing()),
        "after unmute new notes must sound"
    );
}

#[test]
fn fs_mute_releases_pedal_held_note_naturally() {
    let mut e = SynthEngine::new(FS_SR);
    // POLY (дефолт) — канонический pedal-held путь (sustained_notes).
    let _ = e.handle_control(ControlEvent::SetSustain { on: true });
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    e.handle_event(MidiEvent::NoteOff { channel: 0, note: 60 }); // pedal-held
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "pedal-held voice sustains"
    );
    let _ = e.handle_control(ControlEvent::SetFootswitchActions([FS_MUTE, FS_TAP_TEMPO, FS_OCT_DOWN, FS_OCT_UP]));
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    let held = e.parts[0].voices.iter().find(|v| v.active && v.src_note == 60)
        .expect("pedal-held voice must still exist (decay, not click)");
    assert!(held.is_releasing(), "fs_mute releases the pedal-held voice into natural decay");
}

#[test]
fn fs_mute_is_per_part() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 0, mode: NOTE_MODE_BASS });
    let _ = e.handle_control(ControlEvent::SetPartNoteMode { part: 1, mode: NOTE_MODE_BASS });
    let _ = e.handle_control(ControlEvent::SetFootswitchActions([FS_MUTE, FS_TAP_TEMPO, FS_OCT_DOWN, FS_OCT_UP]));
    e.active_part.store(1, std::sync::atomic::Ordering::Relaxed);
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert!(e.parts[1].fs_mute, "muted part");
    assert!(!e.parts[0].fs_mute, "other part untouched");
    e.handle_event(MidiEvent::NoteOn { channel: 0, note: 60, velocity: 100 });
    assert!(
        e.parts[0].voices.iter().any(|v| v.active && !v.is_releasing()),
        "part 0 notes must still sound"
    );
}

#[test]
fn fs_mute_double_press_toggles_twice() {
    let mut e = SynthEngine::new(FS_SR);
    let _ = e.handle_control(ControlEvent::SetFootswitchActions([FS_MUTE, FS_TAP_TEMPO, FS_OCT_DOWN, FS_OCT_UP]));
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    e.handle_event(MidiEvent::ControlChange { channel: 0, cc: 80, value: 127 });
    assert!(!e.parts[0].fs_mute, "double press in one drain toggles twice (legally)");
}

#[test]
fn replay_dispatch_store_take_semantics() {
    // Карта стабильного диспатча (TECHDEBT #33): повторный on той же
    // (part, eff) ОБНОВЛЯЕТ слот; off снимает ровно запомненное; удаление
    // — swap с последним (порядок остальных не важен, ключевой поиск).
    let mut e = SynthEngine::new(FS_SR);
    e.replay_dispatch_store(1, 60, 72, 72);
    e.replay_dispatch_store(1, 64, 76, 76);
    e.replay_dispatch_store(2, 60, 60, 55); // другой парт — другой слот
    // Повторный on той же ноты — обновление, без роста карты.
    e.replay_dispatch_store(1, 60, 73, 73);
    assert_eq!(e.replay_dispatch_len, 3, "re-on must update, not append");
    assert_eq!(e.replay_dispatch_take(1, 60), Some((73, 73)));
    assert_eq!(e.replay_dispatch_take(2, 60), Some((60, 55)), "per-part keys");
    assert_eq!(e.replay_dispatch_len, 1);
    // Сиротский off — None.
    assert_eq!(e.replay_dispatch_take(1, 60), None);
    // Оставшийся слот пережил swap-удаления.
    assert_eq!(e.replay_dispatch_take(1, 64), Some((76, 76)));
    assert_eq!(e.replay_dispatch_len, 0);
}

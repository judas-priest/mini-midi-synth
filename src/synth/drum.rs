//! Dedicated drum engine for MIDI channel 10 (GM drum map notes 36-51).
//! Lightweight per-instrument voices, choke groups, velocity-to-timbre,
//! and a built-in step sequencer. Zero heap allocation in the audio path.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

pub const NUM_DRUM_SLOTS: usize = 16; // notes 36..=51
pub const DRUM_NOTE_BASE: u8 = 36;

/// Choke group IDs. 0 = no choke group.
/// Closed HH (42), Pedal HH (44), Open HH (46) share group 1.
const CHOKE_GROUPS: [u8; NUM_DRUM_SLOTS] = [
    0, // 36 Kick
    0, // 37 Side Stick
    0, // 38 Snare
    0, // 39 Clap
    0, // 40 E-Snare
    0, // 41 Low Floor Tom
    1, // 42 Closed HH
    0, // 43 High Floor Tom
    1, // 44 Pedal HH
    0, // 45 Low Tom
    1, // 46 Open HH
    0, // 47 Low-Mid Tom
    0, // 48 Hi-Mid Tom
    2, // 49 Crash (choke group 2 — crash chokes on retrigger)
    0, // 50 High Tom
    0, // 51 Ride
];

const NUM_CHOKE_GROUPS: usize = 2;

/// Metronome click: short decaying sine, synthesized (no samples).
const CLICK_FREQ_ACCENT: f32 = 1600.0; // Hz, beat 1
const CLICK_FREQ_BEAT: f32 = 1000.0;   // Hz, beats 2..4
const CLICK_GAIN_ACCENT: f32 = 0.9;
const CLICK_GAIN_BEAT: f32 = 0.55;
const CLICK_LEN_S: f32 = 0.03;         // 30 ms tail
/// Kit sample note range reachable by remap (SF2 kits place samples here).
pub const KIT_NOTE_LO: u8 = 30;
pub const KIT_NOTE_HI: u8 = 55;

pub const DRUM_NAMES: [&str; NUM_DRUM_SLOTS] = [
    "Kick", "Side Stick", "Snare", "Clap",
    "E-Snare", "Lo Floor Tom", "Closed HH", "Hi Floor Tom",
    "Pedal HH", "Low Tom", "Open HH", "Lo-Mid Tom",
    "Hi-Mid Tom", "Crash", "High Tom", "Ride",
];

/// 808-style metallic oscillator bank frequencies (Hz).
const METAL_FREQS: [f32; 6] = [204.68, 297.64, 369.47, 411.30, 521.77, 585.32];

// ---------------------------------------------------------------------------
// Utility
// ---------------------------------------------------------------------------

/// Pre-compute exponential decay coefficient from time in seconds.
/// `level *= coeff` each sample → reaches ~-60dB after `time_s`.
#[inline(always)]
fn decay_coeff(time_s: f32, sample_rate: f32) -> f32 {
    if time_s < 0.0001 {
        0.0
    } else {
        (-6.908 / (time_s * sample_rate)).exp() // -60dB = exp(-6.908)
    }
}

// ---------------------------------------------------------------------------
// Per-instrument voice structs (no heap, Copy)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct KickVoice {
    phase: f32,
    amp: f32,
    amp_coeff: f32,
    pitch_env: f32,
    pitch_coeff: f32,
    base_freq: f32,
    pitch_amount: f32, // in Hz above base
    click_level: f32,
    click_phase: f32,
    active: bool,
    sample_rate: f32,
}

impl KickVoice {
    fn new(sr: f32) -> Self {
        Self {
            phase: 0.0, amp: 0.0, amp_coeff: 0.0,
            pitch_env: 0.0, pitch_coeff: 0.0,
            base_freq: 50.0, pitch_amount: 250.0,
            click_level: 0.0, click_phase: 0.0,
            active: false, sample_rate: sr,
        }
    }

    fn trigger(&mut self, velocity: f32, params: &DrumSlotParams) {
        self.active = true;
        self.phase = 0.0;
        self.click_phase = 0.0;
        let vel = velocity.powf(0.7);
        self.amp = vel;
        self.amp_coeff = decay_coeff(params.decay * (0.7 + 0.3 * vel), self.sample_rate);
        self.base_freq = 50.0 * (params.tune / 12.0).exp2();
        // Velocity: harder hit = wider pitch sweep
        self.pitch_amount = 250.0 * (0.5 + 0.5 * velocity);
        self.pitch_coeff = decay_coeff(0.03 + 0.02 * (1.0 - velocity), self.sample_rate);
        self.pitch_env = 1.0;
        // Click transient
        self.click_level = 0.3 * velocity.powf(1.5);
    }

    #[inline(always)]
    fn tick(&mut self) -> f32 {
        if !self.active { return 0.0; }
        self.pitch_env *= self.pitch_coeff;
        let freq = self.base_freq + self.pitch_amount * self.pitch_env;
        let tone = (self.phase * TAU).sin();
        self.phase += freq / self.sample_rate;
        self.phase -= self.phase.floor();

        // Click transient (fast sine burst at ~3x frequency)
        let click = if self.click_level > 0.001 {
            let c = (self.click_phase * TAU).sin() * self.click_level;
            self.click_phase += (freq * 3.0) / self.sample_rate;
            self.click_phase -= self.click_phase.floor();
            self.click_level *= 0.995; // very fast decay
            c
        } else {
            0.0
        };

        let out = super::dsp_utils::soft_clip(tone * self.amp + click);
        self.amp *= self.amp_coeff;
        if self.amp < 0.0001 { self.active = false; }
        out
    }

    fn kill(&mut self, fade_samples: f32) {
        if self.active {
            self.amp_coeff = decay_coeff(fade_samples / self.sample_rate, self.sample_rate);
        }
    }
}

#[derive(Clone, Copy)]
/// 909-style snare drum: 3 body oscillators (triangle) + bandpass-filtered noise
/// with separate wire rattle component and transient click.
///
/// Real 909 snare uses two triangle oscillators (180/330 Hz) for the drum head,
/// white noise through a multimode filter for snare wires, and a short click
/// transient for attack definition. We add a 3rd body oscillator for the
/// (0,2) drum head mode and proper 2-pole SVF bandpass for the noise.
struct SnareVoice {
    // 3 body oscillators (triangle waves — 909 uses triangle, not sine)
    phases: [f32; 3],
    body_freqs: [f32; 3],
    body_amp: f32,
    body_coeff: f32,
    // Pitch envelope for body
    pitch_env: f32,
    pitch_coeff: f32,
    // Snare wire noise — 2-pole SVF bandpass
    noise_state: u32,
    noise_amp: f32,
    noise_coeff: f32,
    svf_lp: f32,      // SVF lowpass state
    svf_bp: f32,      // SVF bandpass state (this is our output)
    svf_w: f32,       // SVF frequency coefficient
    svf_q_inv: f32,   // SVF 1/Q
    // Wire rattle — highpass filtered noise, longer tail
    wire_amp: f32,
    wire_coeff: f32,
    wire_hp: f32,
    wire_hp2: f32,     // 2-pole HP for cleaner wire sound
    // Transient click — very short noise burst
    click_amp: f32,
    click_coeff: f32,
    //
    active: bool,
    sample_rate: f32,
}

impl SnareVoice {
    fn new(sr: f32) -> Self {
        Self {
            phases: [0.0; 3],
            body_freqs: [180.0, 330.0, 525.0],
            body_amp: 0.0, body_coeff: 0.0,
            pitch_env: 0.0, pitch_coeff: 0.0,
            noise_state: 0xDEADBEEF,
            noise_amp: 0.0, noise_coeff: 0.0,
            svf_lp: 0.0, svf_bp: 0.0,
            svf_w: 0.0, svf_q_inv: 0.0,
            wire_amp: 0.0, wire_coeff: 0.0,
            wire_hp: 0.0, wire_hp2: 0.0,
            click_amp: 0.0, click_coeff: 0.0,
            active: false, sample_rate: sr,
        }
    }

    fn trigger(&mut self, velocity: f32, params: &DrumSlotParams) {
        self.active = true;
        self.phases = [0.0; 3];
        self.svf_lp = 0.0;
        self.svf_bp = 0.0;
        self.wire_hp = 0.0;
        self.wire_hp2 = 0.0;

        let vel = velocity.powf(0.7);
        let tune_mult = (params.tune / 12.0).exp2();

        // 3 drum head modes: (0,1)=180Hz, (1,1)=330Hz, (0,2)=525Hz
        self.body_freqs[0] = 180.0 * tune_mult;
        self.body_freqs[1] = 330.0 * tune_mult;
        self.body_freqs[2] = 525.0 * tune_mult;

        self.body_amp = vel * 0.55;
        self.body_coeff = decay_coeff(params.decay * 0.35, self.sample_rate);

        // Pitch envelope: fast pitch drop on body (909-style snap)
        self.pitch_env = 1.0;
        self.pitch_coeff = decay_coeff(0.006, self.sample_rate); // 6ms — faster than before

        // Snare wire noise: SVF bandpass centered at ~2.5kHz, Q=1.5
        // Velocity controls snare amount (harder hit = more wire)
        let noise_center = 2500.0 + velocity * 1500.0; // 2.5-4kHz based on velocity
        self.svf_w = (std::f32::consts::PI * noise_center / self.sample_rate).sin().min(0.95);
        self.svf_q_inv = 1.0 / 1.5; // Q = 1.5
        self.noise_amp = vel * (0.35 + 0.65 * velocity);
        self.noise_coeff = decay_coeff(params.decay * 0.55, self.sample_rate);

        // Wire rattle: highpass noise, longer tail, adds sizzle
        self.wire_amp = vel * 0.25 * velocity;
        self.wire_coeff = decay_coeff(params.decay * 0.9, self.sample_rate);

        // Transient click: very short burst for attack definition (909 characteristic)
        self.click_amp = vel * 0.8;
        self.click_coeff = decay_coeff(0.0015, self.sample_rate); // 1.5ms — extremely fast
    }

    #[inline(always)]
    fn tick(&mut self) -> f32 {
        if !self.active { return 0.0; }

        // Pitch envelope
        self.pitch_env *= self.pitch_coeff;
        let pitch_offset = 1.0 + self.pitch_env * 0.5;

        // 3 triangle body oscillators (909 uses triangle, warmer than sine)
        let sr = self.sample_rate;
        let mut body = 0.0_f32;
        let body_levels = [1.0_f32, 0.65, 0.35]; // decreasing amplitude for higher modes
        for (i, &level) in body_levels.iter().enumerate() {
            let f = self.body_freqs[i] * pitch_offset;
            let p = self.phases[i];
            // Triangle wave from phase
            let tri = if p < 0.5 { 4.0 * p - 1.0 } else { 3.0 - 4.0 * p };
            body += tri * level;
            self.phases[i] += f / sr;
            self.phases[i] -= self.phases[i].floor();
        }
        body *= self.body_amp;

        // Snare wire noise through 2-pole SVF bandpass
        let white = (super::dsp_utils::xorshift32(&mut self.noise_state) as f32 / u32::MAX as f32) * 2.0 - 1.0;
        let hp = white - self.svf_lp - self.svf_q_inv * self.svf_bp;
        self.svf_bp += self.svf_w * hp;
        self.svf_lp += self.svf_w * self.svf_bp;
        let noise = self.svf_bp * self.noise_amp;

        // Wire rattle: 2-pole highpass at ~4kHz for sizzle
        let white2 = (super::dsp_utils::xorshift32(&mut self.noise_state) as f32 / u32::MAX as f32) * 2.0 - 1.0;
        self.wire_hp += 0.25 * (white2 - self.wire_hp);
        self.wire_hp2 += 0.25 * (self.wire_hp - self.wire_hp2);
        let wire = (white2 - self.wire_hp2) * self.wire_amp;

        // Transient click
        let click = ((super::dsp_utils::xorshift32(&mut self.noise_state) as f32 / u32::MAX as f32) * 2.0 - 1.0) * self.click_amp;

        // Decay all envelopes
        self.body_amp *= self.body_coeff;
        self.noise_amp *= self.noise_coeff;
        self.wire_amp *= self.wire_coeff;
        self.click_amp *= self.click_coeff;

        if self.body_amp < 0.0001 && self.noise_amp < 0.0001
            && self.wire_amp < 0.0001 && self.click_amp < 0.0001
        {
            self.active = false;
        }

        super::dsp_utils::soft_clip(body + noise + wire + click)
    }

    fn kill(&mut self, fade_samples: f32) {
        if self.active {
            let c = decay_coeff(fade_samples / self.sample_rate, self.sample_rate);
            self.body_coeff = c;
            self.noise_coeff = c;
            self.wire_coeff = c;
            self.click_coeff = c;
        }
    }
}

/// 808-style metallic oscillator: 6 square waves, multiply signs, then filter.
/// Uses dual bandpass filters at 3440 Hz and 7100 Hz for authentic 808 character.
/// Used for hi-hat (closed/open/pedal), crash, ride.
#[derive(Clone, Copy)]
struct MetalVoice {
    phases: [f32; 6],
    freqs: [f32; 6],
    amp: f32,
    amp_coeff: f32,
    bp1_state: f32,  // bandpass 1 at ~3440 Hz
    bp1_d1: f32,
    bp2_state: f32,  // bandpass 2 at ~7100 Hz
    bp2_d1: f32,
    hp_state: f32,   // final highpass
    active: bool,
    sample_rate: f32,
}

impl MetalVoice {
    fn new(sr: f32) -> Self {
        Self {
            phases: [0.0; 6],
            freqs: METAL_FREQS,
            amp: 0.0, amp_coeff: 0.0,
            bp1_state: 0.0, bp1_d1: 0.0,
            bp2_state: 0.0, bp2_d1: 0.0,
            hp_state: 0.0,
            active: false, sample_rate: sr,
        }
    }

    fn trigger(&mut self, velocity: f32, decay_time: f32, params: &DrumSlotParams) {
        self.active = true;
        self.phases = [0.0; 6];
        self.bp1_state = 0.0; self.bp1_d1 = 0.0;
        self.bp2_state = 0.0; self.bp2_d1 = 0.0;
        self.hp_state = 0.0;
        let vel = velocity.powf(0.7);
        self.amp = vel;
        self.amp_coeff = decay_coeff(decay_time * params.decay, self.sample_rate);
        let tune_mult = (params.tune / 12.0).exp2();
        for (freq, &metal_freq) in self.freqs.iter_mut().zip(METAL_FREQS.iter()) {
            *freq = metal_freq * tune_mult;
        }
    }

    #[inline(always)]
    fn tick(&mut self) -> f32 {
        if !self.active { return 0.0; }

        let sr = self.sample_rate;

        // 6 square oscillators, multiply signs
        let mut metallic = 1.0_f32;
        for i in 0..6 {
            let sign = if self.phases[i] < 0.5 { 1.0 } else { -1.0 };
            metallic *= sign;
            self.phases[i] += self.freqs[i] / sr;
            self.phases[i] -= self.phases[i].floor();
        }

        // Dual bandpass filters for authentic 808 hi-hat character

        // BP1 at ~3440 Hz (one-pole LP differenced for bandpass)
        let coeff1 = (std::f32::consts::PI * 3440.0 / sr).sin().min(0.99);
        self.bp1_state += coeff1 * (metallic - self.bp1_state);
        let bp1 = self.bp1_state - self.bp1_d1;
        self.bp1_d1 = self.bp1_state;

        // BP2 at ~7100 Hz
        let coeff2 = (std::f32::consts::PI * 7100.0 / sr).sin().min(0.99);
        self.bp2_state += coeff2 * (metallic - self.bp2_state);
        let bp2 = self.bp2_state - self.bp2_d1;
        self.bp2_d1 = self.bp2_state;

        // Mix parallel bandpasses and apply highpass
        let mixed = bp1 + bp2 * 0.7;
        self.hp_state += 0.15 * (mixed - self.hp_state);
        let out = mixed - self.hp_state;

        let result = out * self.amp;
        self.amp *= self.amp_coeff;
        if self.amp < 0.0001 { self.active = false; }
        result
    }

    fn kill(&mut self, fade_samples: f32) {
        if self.active {
            self.amp_coeff = decay_coeff(fade_samples / self.sample_rate, self.sample_rate);
        }
    }
}

/// Hand clap: 4 rapid noise bursts + decay tail.
#[derive(Clone, Copy)]
struct ClapVoice {
    noise_state: u32,
    amp: f32,
    amp_coeff: f32,
    // Burst sequencing
    burst_index: u8,    // 0-3 = bursts, 4 = tail
    burst_timer: f32,   // samples remaining in current burst/gap
    burst_amp: f32,     // envelope within burst
    bp_state: [f32; 2],
    filter_freq: f32,
    active: bool,
    sample_rate: f32,
}

impl ClapVoice {
    fn new(sr: f32) -> Self {
        Self {
            noise_state: 0xCAFEBABE,
            amp: 0.0, amp_coeff: 0.0,
            burst_index: 0, burst_timer: 0.0, burst_amp: 0.0,
            bp_state: [0.0; 2], filter_freq: 0.08,
            active: false, sample_rate: sr,
        }
    }

    fn trigger(&mut self, velocity: f32, params: &DrumSlotParams) {
        self.active = true;
        self.bp_state = [0.0; 2];
        let vel = velocity.powf(0.7);
        self.amp = vel;
        self.amp_coeff = decay_coeff(params.decay * 0.6, self.sample_rate);
        self.burst_index = 0;
        self.burst_timer = self.sample_rate * 0.008; // 8ms per burst
        self.burst_amp = 1.0;
        self.filter_freq = 0.05 + 0.06 * velocity;
    }

    #[inline(always)]
    fn tick(&mut self) -> f32 {
        if !self.active { return 0.0; }

        let white = (super::dsp_utils::xorshift32(&mut self.noise_state) as f32 / u32::MAX as f32) * 2.0 - 1.0;

        // Bandpass filter (~1.1kHz center)
        self.bp_state[0] += self.filter_freq * (white - self.bp_state[0]);
        self.bp_state[1] += self.filter_freq * (self.bp_state[0] - self.bp_state[1]);
        let filtered = self.bp_state[0] - self.bp_state[1];

        let env = if self.burst_index < 4 {
            // Burst phase: 4 bursts with gaps
            self.burst_timer -= 1.0;
            if self.burst_timer <= 0.0 {
                self.burst_index += 1;
                if self.burst_index < 4 {
                    self.burst_timer = self.sample_rate * 0.011; // 11ms gap+burst
                    self.burst_amp = 1.0;
                }
            }
            self.burst_amp *= 0.997; // fast decay within burst
            self.burst_amp
        } else {
            // Tail phase
            self.amp *= self.amp_coeff;
            1.0
        };

        let out = filtered * env * self.amp;
        if self.burst_index >= 4 && self.amp < 0.0001 { self.active = false; }
        super::dsp_utils::soft_clip(out)
    }

    fn kill(&mut self, fade_samples: f32) {
        if self.active {
            self.amp_coeff = decay_coeff(fade_samples / self.sample_rate, self.sample_rate);
            self.burst_index = 4; // skip to tail
        }
    }
}

/// Tom voice: sine + pitch envelope (like kick but higher freq, shorter).
#[derive(Clone, Copy)]
struct TomVoice {
    phase: f32,
    amp: f32,
    amp_coeff: f32,
    pitch_env: f32,
    pitch_coeff: f32,
    base_freq: f32,
    pitch_amount: f32,
    active: bool,
    sample_rate: f32,
}

impl TomVoice {
    fn new(sr: f32) -> Self {
        Self {
            phase: 0.0, amp: 0.0, amp_coeff: 0.0,
            pitch_env: 0.0, pitch_coeff: 0.0,
            base_freq: 150.0, pitch_amount: 80.0,
            active: false, sample_rate: sr,
        }
    }

    fn trigger(&mut self, velocity: f32, base_freq: f32, params: &DrumSlotParams) {
        self.active = true;
        self.phase = 0.0;
        let vel = velocity.powf(0.7);
        self.amp = vel;
        self.base_freq = base_freq * (params.tune / 12.0).exp2();
        self.amp_coeff = decay_coeff(params.decay * (0.6 + 0.4 * vel), self.sample_rate);
        self.pitch_amount = 80.0 * (0.5 + 0.5 * velocity);
        self.pitch_env = 1.0;
        self.pitch_coeff = decay_coeff(0.015, self.sample_rate);
    }

    #[inline(always)]
    fn tick(&mut self) -> f32 {
        if !self.active { return 0.0; }
        self.pitch_env *= self.pitch_coeff;
        let freq = self.base_freq + self.pitch_amount * self.pitch_env;
        let out = (self.phase * TAU).sin() * self.amp;
        self.phase += freq / self.sample_rate;
        self.phase -= self.phase.floor();
        self.amp *= self.amp_coeff;
        if self.amp < 0.0001 { self.active = false; }
        out
    }

    fn kill(&mut self, fade_samples: f32) {
        if self.active {
            self.amp_coeff = decay_coeff(fade_samples / self.sample_rate, self.sample_rate);
        }
    }
}

/// Click/rimshot: short bandpass noise burst.
#[derive(Clone, Copy)]
struct ClickVoice {
    noise_state: u32,
    amp: f32,
    amp_coeff: f32,
    bp_state: [f32; 2],
    filter_freq: f32,
    // Short triangle for tonal "ping"
    phase: f32,
    tone_freq: f32,
    tone_amp: f32,
    tone_coeff: f32,
    active: bool,
    sample_rate: f32,
}

impl ClickVoice {
    fn new(sr: f32) -> Self {
        Self {
            noise_state: 0xFEEDFACE,
            amp: 0.0, amp_coeff: 0.0,
            bp_state: [0.0; 2], filter_freq: 0.2,
            phase: 0.0, tone_freq: 400.0, tone_amp: 0.0, tone_coeff: 0.0,
            active: false, sample_rate: sr,
        }
    }

    fn trigger(&mut self, velocity: f32, params: &DrumSlotParams) {
        self.active = true;
        self.bp_state = [0.0; 2];
        self.phase = 0.0;
        let vel = velocity.powf(0.7);
        self.amp = vel * 0.8;
        self.amp_coeff = decay_coeff(0.02 * params.decay, self.sample_rate); // ~20ms * decay
        self.tone_freq = 400.0 * (params.tune / 12.0).exp2();
        self.tone_amp = vel * 0.5;
        self.tone_coeff = decay_coeff(0.003, self.sample_rate); // 3ms
        self.filter_freq = 0.15 + 0.15 * velocity;
    }

    #[inline(always)]
    fn tick(&mut self) -> f32 {
        if !self.active { return 0.0; }

        // Noise component
        let white = (super::dsp_utils::xorshift32(&mut self.noise_state) as f32 / u32::MAX as f32) * 2.0 - 1.0;
        self.bp_state[0] += self.filter_freq * (white - self.bp_state[0]);
        self.bp_state[1] += self.filter_freq * (self.bp_state[0] - self.bp_state[1]);
        let noise = (self.bp_state[0] - self.bp_state[1]) * self.amp;

        // Triangle tone "ping"
        let tri = (2.0 * (2.0 * self.phase - 1.0).abs() - 1.0) * self.tone_amp;
        self.phase += self.tone_freq / self.sample_rate;
        self.phase -= self.phase.floor();
        self.tone_amp *= self.tone_coeff;

        self.amp *= self.amp_coeff;
        if self.amp < 0.0001 && self.tone_amp < 0.0001 { self.active = false; }
        super::dsp_utils::soft_clip(noise + tri)
    }

    fn kill(&mut self, fade_samples: f32) {
        if self.active {
            self.amp_coeff = decay_coeff(fade_samples / self.sample_rate, self.sample_rate);
            self.tone_coeff = self.amp_coeff;
        }
    }
}

// ---------------------------------------------------------------------------
// Unified drum voice enum
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum DrumVoice {
    Kick(KickVoice),
    Snare(SnareVoice),
    Metal(MetalVoice),
    Clap(ClapVoice),
    Tom(TomVoice),
    Click(ClickVoice),
}

impl DrumVoice {
    #[inline(always)]
    fn tick(&mut self) -> f32 {
        match self {
            Self::Kick(v) => v.tick(),
            Self::Snare(v) => v.tick(),
            Self::Metal(v) => v.tick(),
            Self::Clap(v) => v.tick(),
            Self::Tom(v) => v.tick(),
            Self::Click(v) => v.tick(),
        }
    }

    fn set_sample_rate(&mut self, sr: f32) {
        // Voice structs are plain Copy — rebuild is a stack assignment, no heap.
        match self {
            Self::Kick(v) => *v = KickVoice::new(sr),
            Self::Click(v) => *v = ClickVoice::new(sr),
            Self::Snare(v) => *v = SnareVoice::new(sr),
            Self::Clap(v) => *v = ClapVoice::new(sr),
            Self::Tom(v) => *v = TomVoice::new(sr),
            Self::Metal(v) => *v = MetalVoice::new(sr),
        }
    }

    fn kill_fade(&mut self, fade_samples: f32) {
        match self {
            Self::Kick(v) => v.kill(fade_samples),
            Self::Snare(v) => v.kill(fade_samples),
            Self::Metal(v) => v.kill(fade_samples),
            Self::Clap(v) => v.kill(fade_samples),
            Self::Tom(v) => v.kill(fade_samples),
            Self::Click(v) => v.kill(fade_samples),
        }
    }

    fn is_active(&self) -> bool {
        match self {
            Self::Kick(v) => v.active,
            Self::Snare(v) => v.active,
            Self::Metal(v) => v.active,
            Self::Clap(v) => v.active,
            Self::Tom(v) => v.active,
            Self::Click(v) => v.active,
        }
    }
}

// ---------------------------------------------------------------------------
// Per-slot parameters (tunable from GUI)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DrumSlotParams {
    pub level: f32,   // 0..1
    pub pan: f32,     // -1..+1
    pub tune: f32,    // semitones offset (-24..+24)
    pub decay: f32,   // multiplier on default decay (0.1..4.0)
}

impl Default for DrumSlotParams {
    fn default() -> Self {
        Self { level: 0.8, pan: 0.0, tune: 0.0, decay: 1.0 }
    }
}

// ---------------------------------------------------------------------------
// Step sequencer
// ---------------------------------------------------------------------------

const MAX_STEPS: usize = 16;
const MAX_PATTERNS: usize = 8;
/// "No pending pattern" sentinel (#32 Phase 5).
const NO_PATTERN: u8 = 0xFF;

#[derive(Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct StepData {
    pub velocity: u8, // 0 = off, 1-127 = on
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct DrumPattern {
    pub steps: [[StepData; MAX_STEPS]; NUM_DRUM_SLOTS],
    pub length: u8, // 1..16
    /// Beats per bar of the intended signature (2..=4, default 4). The bar
    /// the sequencer loops IS `length` steps, so the engine never reads this
    /// today: metronome accent stays at step 0, which is always the downbeat.
    /// Persists the signature for kit files and GUI highlighting; must equal
    /// `length / 4` whenever the GUI signature buttons are used.
    #[serde(default = "default_beats_per_bar")]
    pub beats_per_bar: u8,
}

fn default_beats_per_bar() -> u8 { 4 }

impl Default for DrumPattern {
    fn default() -> Self {
        Self {
            steps: [[StepData::default(); MAX_STEPS]; NUM_DRUM_SLOTS],
            length: 16,
            beats_per_bar: 4,
        }
    }
}

pub struct StepSequencer {
    pub patterns: [DrumPattern; MAX_PATTERNS],
    pub current_pattern: u8,
    pub playing: bool,
    pub recording: bool,
    pub bpm: f32,
    pub swing: f32, // 0.0 = straight, 0.66 = triplet feel
    pub current_step: u8,
    phase_acc: f64, // fractional sample accumulator
    /// Pre-allocated undo snapshot buffer. The old design Option<Box<..>>-ed a
    /// fresh snapshot on every destructive op (Box::new on the audio thread)
    /// and dropped the redo box inside cancel_redo (free on the audio thread).
    /// Now the buffers are created ONLY here in new() (non-RT) and undo/redo
    /// are plain array swaps; `*_used` gates whether the buffer holds a
    /// meaningful snapshot.
    undo_buf: Box<[DrumPattern; MAX_PATTERNS]>,
    /// True when undo_buf holds a snapshot (old `undo_snapshot.is_some()`).
    undo_used: bool,
    /// Shared atom so the GUI thread can check undo availability without
    /// touching the (potentially mid-mutation) sequencer itself.
    undo_atom: Arc<AtomicBool>,
    /// Pre-allocated redo snapshot buffer — see undo_buf.
    redo_buf: Box<[DrumPattern; MAX_PATTERNS]>,
    /// True when redo_buf holds a snapshot (old `redo_snapshot.is_some()`).
    redo_used: bool,
    /// Pre-allocated GUI sync boxes (created ONLY in the constructor, on a
    /// non-RT thread): undo()/redo() fill one and ship it to the GUI via
    /// ParamFeedback::DrumPatternsSync; the GUI returns it through
    /// ControlEvent::DrumPatternsSyncReturn and it is stored back here.
    sync_pool: [Option<Box<[DrumPattern; MAX_PATTERNS]>>; 2],
    /// Shared flag for the GUI LED (pad 32 white when armed).
    redo_atom: Arc<AtomicBool>,
    /// Quantized switch (#32 Phase 5): pattern queued by the GUI, applied at
    /// the next pattern boundary (wrap to step 0). NO_PATTERN = none.
    pending_pattern: u8,
    /// Chain members bitmask (bit i = pattern i plays in the chain).
    chain_mask: u8,
    /// Shared atom with the live pattern: the GUI mirror reads ONLY this, so
    /// grid/console/LED stay truthful after chain switches.
    pattern_atom: Arc<AtomicU8>,
    /// True on the sample where the phase actually stepped (wrap branch of
    /// tick). Length-1 patterns never change current_step, so the metronome
    /// gate uses this instead of a step comparison (audit rhythm #9).
    pub step_wrapped: bool,
}

impl StepSequencer {
    fn new() -> Self {
        Self {
            patterns: [DrumPattern::default(); MAX_PATTERNS],
            current_pattern: 0,
            playing: false,
            recording: false,
            bpm: 120.0,
            swing: 0.0,
            current_step: 0,
            phase_acc: 0.0,
            undo_buf: Box::new([DrumPattern::default(); MAX_PATTERNS]),
            undo_used: false,
            undo_atom: Arc::new(AtomicBool::new(false)),
            redo_buf: Box::new([DrumPattern::default(); MAX_PATTERNS]),
            redo_used: false,
            sync_pool: [
                Some(Box::new([DrumPattern::default(); MAX_PATTERNS])),
                Some(Box::new([DrumPattern::default(); MAX_PATTERNS])),
            ],
            redo_atom: Arc::new(AtomicBool::new(false)),
            pending_pattern: NO_PATTERN,
            chain_mask: 0,
            pattern_atom: Arc::new(AtomicU8::new(0)),
            step_wrapped: false,
        }
    }

    pub fn pattern_atom(&self) -> Arc<AtomicU8> {
        self.pattern_atom.clone()
    }

    /// Live pattern as the audio thread sees it (GUI mirror source of truth).
    pub fn pattern(&self) -> u8 {
        self.pattern_atom.load(Ordering::Relaxed)
    }

    fn sync_pattern_atom(&self) {
        self.pattern_atom.store(self.current_pattern, Ordering::Relaxed);
    }

    /// Queue a quantized pattern switch: applied at the next pattern boundary.
    /// Applies immediately when there is no observable boundary — sequencer
    /// stopped (no clock at all) or current pattern length 1 (every step is a
    /// boundary; the wrap-detect below never fires on length 1).
    pub fn queue_pattern(&mut self, pattern: u8) {
        if pattern as usize >= self.patterns.len() { return; }
        if !self.playing || self.patterns[self.current_pattern as usize].length <= 1 {
            self.current_pattern = pattern;
            self.pending_pattern = NO_PATTERN; // немедленный выбор перебивает очередь (audit rhythm #7)
            self.sync_pattern_atom();
        } else {
            self.pending_pattern = pattern;
        }
    }

    /// Chain mode toggle. Enabling seeds the chain with the current pattern so
    /// the chain is always well-defined; disabling clears all marks.
    pub fn set_chain(&mut self, on: bool) {
        self.chain_mask = if on { 1 << self.current_pattern } else { 0 };
    }

    /// Toggle one pattern's membership in the chain.
    pub fn chain_toggle(&mut self, pattern: u8) {
        if pattern as usize >= MAX_PATTERNS { return; }
        self.chain_mask ^= 1 << pattern;
    }

    /// Immediate switch (hardware console transport path). Unlike the
    /// quantized queue this must sync the atom here: while stopped tick()
    /// never runs, and the stopped GUI would otherwise never learn about the
    /// switch.
    pub fn set_pattern_immediate(&mut self, pattern: u8) {
        if pattern as usize >= self.patterns.len() { return; }
        self.current_pattern = pattern;
        self.pending_pattern = NO_PATTERN; // немедленный выбор перебивает очередь (audit rhythm #7)
        self.sync_pattern_atom();
    }

    /// First chain member after `current` cyclically; nothing marked -> stay.
    fn next_chain(&self) -> u8 {
        let cur = self.current_pattern as usize;
        for off in 1..=MAX_PATTERNS {
            let idx = (cur + off) % MAX_PATTERNS;
            if self.chain_mask & (1 << idx) != 0 { return idx as u8; }
        }
        self.current_pattern
    }

    pub fn undo_atom(&self) -> Arc<AtomicBool> {
        self.undo_atom.clone()
    }

    pub fn undo_available(&self) -> bool {
        self.undo_atom.load(Ordering::Relaxed)
    }

    fn sync_undo_atom(&self) {
        self.undo_atom.store(self.undo_used, Ordering::Relaxed);
    }

    /// Redo the last undone destructive op (single level, same buffer pattern
    /// as undo). undo() pushes the pre-restore state here; redo() swaps it
    /// back and re-arms undo.
    /// Returns the RESTORED patterns (see undo()).
    pub fn redo(&mut self) -> Option<Box<[DrumPattern; 8]>> {
        let mut out = None;
        if self.redo_used {
            // Swap in the redo payload; redo_buf now holds the pre-redo state,
            // which becomes the undo payload (two stale-content swaps — both
            // buffers are fully overwritten before their next use, use is
            // gated by *_used).
            std::mem::swap(&mut self.patterns, &mut *self.redo_buf);
            std::mem::swap(&mut *self.redo_buf, &mut *self.undo_buf);
            self.undo_used = true;
            self.redo_used = false;
            out = self.take_sync_box();
        }
        self.sync_undo_atom();
        self.sync_redo_atom();
        out
    }

    /// A new destructive op invalidates redo: the saved state is stale and
    /// redoing it would resurrect patterns the user has since replaced.
    /// Flag clear only — the box must NOT be dropped here (audio thread).
    pub fn cancel_redo(&mut self) {
        self.redo_used = false;
        self.sync_redo_atom();
    }

    fn sync_redo_atom(&self) {
        self.redo_atom.store(self.redo_used, Ordering::Relaxed);
    }

    /// Refill a free sync slot. Audio-thread path (DrumPatternsSyncReturn
    /// handler): store-only, no heap operations. Returns Err(box) when both
    /// slots are occupied (protocol imbalance — must not happen: at most two
    /// boxes can be in flight); the caller must then hand the box to the
    /// trash queue instead of dropping it on the audio thread.
    pub fn return_sync_box(&mut self, b: Box<[DrumPattern; MAX_PATTERNS]>) -> Result<(), Box<[DrumPattern; MAX_PATTERNS]>> {
        for slot in &mut self.sync_pool {
            if slot.is_none() {
                *slot = Some(b);
                return Ok(());
            }
        }
        Err(b)
    }

    /// Take a free sync box and fill it with the current patterns. Best-effort
    /// GUI sync — if both boxes are still in flight the sync is skipped and
    /// counted (metrics), the GUI mirror goes stale until the next successful
    /// one. Never allocates.
    fn take_sync_box(&mut self) -> Option<Box<[DrumPattern; MAX_PATTERNS]>> {
        for slot in &mut self.sync_pool {
            if let Some(mut b) = slot.take() {
                *b = self.patterns;
                return Some(b);
            }
        }
        crate::metrics::METRICS.note_drum_sync_drop();
        None
    }

    pub fn redo_atom(&self) -> Arc<AtomicBool> {
        self.redo_atom.clone()
    }

    pub fn redo_available(&self) -> bool {
        self.redo_atom.load(Ordering::Relaxed)
    }

    /// Clear all steps in the current pattern.
    pub fn clear_pattern(&mut self) {
        self.cancel_redo();
        *self.undo_buf = self.patterns;
        self.undo_used = true;
        let pat = &mut self.patterns[self.current_pattern as usize];
        pat.steps = [[StepData::default(); MAX_STEPS]; NUM_DRUM_SLOTS];
        self.sync_undo_atom();
    }

    /// Undo last clear or restore pre-recording state. The pre-restore state
    /// goes to redo_buf so redo() can bring it back.
    /// Returns the RESTORED patterns in a pool sync box so the audio thread
    /// can push them to the GUI without allocating — the GUI mirror otherwise
    /// goes stale after an engine-side undo ("notes on screen, no sound").
    pub fn undo(&mut self) -> Option<Box<[DrumPattern; 8]>> {
        let mut out = None;
        if self.undo_used {
            // Swap in the undo payload; undo_buf now holds the pre-restore
            // state, which becomes the redo payload.
            std::mem::swap(&mut self.patterns, &mut *self.undo_buf);
            std::mem::swap(&mut *self.undo_buf, &mut *self.redo_buf);
            self.redo_used = true;
            self.undo_used = false;
            out = self.take_sync_box();
        }
        self.sync_undo_atom();
        self.sync_redo_atom();
        out
    }

    /// Save snapshot before destructive operation (e.g. recording start).
    pub fn save_snapshot(&mut self) {
        self.cancel_redo();
        *self.undo_buf = self.patterns;
        self.undo_used = true;
        self.sync_undo_atom();
    }

    /// Advance sequencer by one sample. Returns list of (slot_index, velocity) to trigger.
    /// Uses a fixed-size array to avoid allocation.
    #[inline]
    fn tick(&mut self, sample_rate: f32) -> [(u8, u8); NUM_DRUM_SLOTS] {
        let mut triggers = [(0u8, 0u8); NUM_DRUM_SLOTS];
        self.step_wrapped = false;
        if !self.playing { return triggers; }

        let steps_per_beat = 4.0_f64; // 16th notes
        let samples_per_step = (sample_rate as f64 * 60.0) / (self.bpm as f64 * steps_per_beat);

        // Swing: odd steps delayed
        let swing_offset = if self.current_step % 2 == 1 {
            samples_per_step * self.swing as f64 * 0.5
        } else {
            0.0
        };

        self.phase_acc += 1.0;
        if self.phase_acc >= samples_per_step + swing_offset {
            self.phase_acc -= samples_per_step + swing_offset;
            self.step_wrapped = true;
            let pattern = &self.patterns[self.current_pattern as usize];
            let step = self.current_step as usize;
            if step < pattern.length as usize {
                for (slot, trigger) in triggers.iter_mut().enumerate() {
                    let vel = pattern.steps[slot][step].velocity;
                    if vel > 0 {
                        *trigger = (1, vel);
                    }
                }
            }
            let prev_step = self.current_step;
            self.current_step = (self.current_step + 1) % pattern.length.max(1);
            // #32 Phase 5: apply the queued pattern / advance the chain ONLY
            // on a real wrap (prev != 0 && now == 0). Length-1 patterns never
            // wrap here — chain does not cycle on them, and a queued switch
            // was already applied immediately in queue_pattern().
            if prev_step != 0 && self.current_step == 0 {
                if self.pending_pattern != NO_PATTERN {
                    self.current_pattern = self.pending_pattern;
                    self.pending_pattern = NO_PATTERN;
                } else if self.chain_mask != 0 {
                    self.current_pattern = self.next_chain();
                }
                self.sync_pattern_atom();
            }
        }
        triggers
    }

    /// Record a hit quantized to the nearest step.
    /// NOTE (#32 Phase 5, deliberate): hits land in the CURRENT (audible)
    /// pattern even if a switch is already queued or a chain is armed — what
    /// you hear is what you record. A chain likewise scatters recorded hits
    /// across its members: each bar belongs to its own pattern.
    /// `current_step` points to the NEXT step (already advanced after trigger),
    /// so we compute the nearest step using phase_acc:
    /// - phase_acc small → just advanced → nearest is previous step (the one that just played)
    /// - phase_acc large → about to advance → nearest is current_step (the upcoming one)
    pub fn record_hit(&mut self, slot: usize, velocity: u8, sample_rate: f32) -> Option<(u8, u8, u8)> {
        if !self.recording || !self.playing { return None; }
        if slot >= NUM_DRUM_SLOTS { return None; }
        let pat_idx = self.current_pattern;
        let pat = &mut self.patterns[pat_idx as usize];
        let len = pat.length;

        let samples_per_step = (sample_rate as f64 * 60.0) / (self.bpm as f64 * 4.0);
        let step = if self.phase_acc < samples_per_step * 0.5 {
            // Just passed a step boundary → record to the step that just triggered
            (self.current_step as usize + len as usize - 1) % len as usize
        } else {
            // Closer to next step → record to upcoming step
            self.current_step as usize
        };

        if step < len as usize {
            pat.steps[slot][step].velocity = velocity;
            Some((pat_idx, slot as u8, step as u8))
        } else {
            None
        }
    }

    pub fn reset(&mut self) {
        self.current_step = 0;
        self.phase_acc = 0.0;
    }
}

// ---------------------------------------------------------------------------
// Drum Engine
// ---------------------------------------------------------------------------

/// Default base frequencies for tom slots.
const TOM_FREQS: [(usize, f32); 6] = [
    (5, 80.0),   // 41 Low Floor Tom
    (7, 110.0),  // 43 High Floor Tom
    (9, 130.0),  // 45 Low Tom
    (11, 160.0), // 47 Low-Mid Tom
    (12, 200.0), // 48 Hi-Mid Tom
    (14, 240.0), // 50 High Tom
];

/// Sequencer triggers returned from tick() for SF2 routing.
pub struct DrumTriggers {
    pub triggers: [(u8, u8); NUM_DRUM_SLOTS], // (fire, velocity_raw)
    pub count: usize,
}

pub struct DrumEngine {
    voices: [DrumVoice; NUM_DRUM_SLOTS],
    pub params: [DrumSlotParams; NUM_DRUM_SLOTS],
    /// Mute слота: гасит и секвенсорные, и live-удары (но не запись в сетку).
    pub slot_mutes: [bool; NUM_DRUM_SLOTS],
    pub sequencer: StepSequencer,
    pub volume: f32,
    pub enabled: bool,
    pub sf2_mode: bool,
    /// Velocity off: every hit triggers at 127 (velocity-less controllers)
    pub fixed_velocity: bool,
    /// Incoming pad note -> internal slot. remap[note-36] = slot (0..16).
    pub remap: [u8; NUM_DRUM_SLOTS],
    /// Per-pad velocity override, indexed by incoming note - 36.  0 = Off
    /// (use incoming/master velocity).
    pub pad_vel: [u8; NUM_DRUM_SLOTS],
    /// Metronome click on every beat (step % 4 == 0) while playing.
    pub metronome: bool,
    // Click oscillator state — plain fields only (RT-safe, no alloc/lock).
    click_phase: f32,
    click_phase_inc: f32,
    click_env: f32,
    click_decay: f32,
    /// Per-note choke group ids for the SF2 path, indexed by (note - 30).
    /// Defaults to the GM layout (CHOKE_GROUPS shifted); replaced per-kit by
    /// the GUI from the kit's sample names.
    pub choke_groups: [u8; 26],
    /// SF2 choke: last triggered note per choke group (0 = none).
    group_last_note: [u8; NUM_CHOKE_GROUPS],
    sample_rate: f32,
    /// Shared atom for GUI to read current step position.
    step_atom: Arc<AtomicU8>,
    /// Shared atoms for GUI to read play/rec state (set by engine, read by GUI).
    play_atom: Arc<AtomicU8>,
    rec_atom: Arc<AtomicU8>,
}

impl DrumEngine {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate;
        let voices = [
            DrumVoice::Kick(KickVoice::new(sr)),        // 36 Kick
            DrumVoice::Click(ClickVoice::new(sr)),       // 37 Side Stick
            DrumVoice::Snare(SnareVoice::new(sr)),       // 38 Snare
            DrumVoice::Clap(ClapVoice::new(sr)),         // 39 Clap
            DrumVoice::Snare(SnareVoice::new(sr)),       // 40 E-Snare
            DrumVoice::Tom(TomVoice::new(sr)),           // 41 Low Floor Tom
            DrumVoice::Metal(MetalVoice::new(sr)),       // 42 Closed HH
            DrumVoice::Tom(TomVoice::new(sr)),           // 43 High Floor Tom
            DrumVoice::Metal(MetalVoice::new(sr)),       // 44 Pedal HH
            DrumVoice::Tom(TomVoice::new(sr)),           // 45 Low Tom
            DrumVoice::Metal(MetalVoice::new(sr)),       // 46 Open HH
            DrumVoice::Tom(TomVoice::new(sr)),           // 47 Low-Mid Tom
            DrumVoice::Tom(TomVoice::new(sr)),           // 48 Hi-Mid Tom
            DrumVoice::Metal(MetalVoice::new(sr)),       // 49 Crash
            DrumVoice::Tom(TomVoice::new(sr)),           // 50 High Tom
            DrumVoice::Metal(MetalVoice::new(sr)),       // 51 Ride
        ];
        Self {
            voices,
            params: [DrumSlotParams::default(); NUM_DRUM_SLOTS],
            slot_mutes: [false; NUM_DRUM_SLOTS],
            sequencer: StepSequencer::new(),
            volume: 0.8,
            enabled: true,
            sf2_mode: false,
            fixed_velocity: false,
            metronome: false,
            click_phase: 0.0,
            click_phase_inc: 0.0,
            click_env: 0.0,
            click_decay: 0.0,
            remap: core::array::from_fn(|i| DRUM_NOTE_BASE + i as u8),
            pad_vel: [0u8; NUM_DRUM_SLOTS],
            choke_groups: {
                // GM table covers notes 36..=51 -> indices 6..=21 of the 30..=55 range
                let mut t = [0u8; 26];
                for (i, g) in CHOKE_GROUPS.iter().enumerate() { t[i + 6] = *g; }
                t
            },
            group_last_note: [0u8; NUM_CHOKE_GROUPS],
            sample_rate,
            step_atom: Arc::new(AtomicU8::new(0)),
            play_atom: Arc::new(AtomicU8::new(0)),
            rec_atom: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn step_atom(&self) -> Arc<AtomicU8> {
        self.step_atom.clone()
    }

    pub fn play_atom(&self) -> Arc<AtomicU8> {
        self.play_atom.clone()
    }

    pub fn rec_atom(&self) -> Arc<AtomicU8> {
        self.rec_atom.clone()
    }

    pub fn undo_atom(&self) -> Arc<AtomicBool> {
        self.sequencer.undo_atom()
    }

    /// Probe for the live sequencer pattern (#32 Phase 5): the GUI mirror
    /// reads this so it stays truthful after chain switches.
    pub fn pattern_atom(&self) -> Arc<AtomicU8> {
        self.sequencer.pattern_atom()
    }

    pub fn redo_atom(&self) -> Arc<AtomicBool> {
        self.sequencer.redo_atom()
    }

    pub fn undo_available(&self) -> bool {
        self.sequencer.undo_available()
    }

    /// Pad-transport record toggle: snapshots before enabling so undo
    /// reverts exactly what this recording added (same as DrumSeqRecord).
    pub fn set_recording(&mut self, on: bool) {
        if on && !self.sequencer.recording {
            self.sequencer.save_snapshot();
        }
        self.sequencer.recording = on;
        self.rec_atom.store(on as u8, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_playing(&mut self, on: bool) {
        self.sequencer.playing = on;
        self.play_atom.store(on as u8, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        // Called from the audio callback on JACK rate change — must be
        // allocation-free. Explicit updates only: no `*self = Self::new`
        // dance (it allocated 5 Arcs and silently reset any field the
        // save/restore list forgot). User state (params, sequencer, atoms,
        // remap, pad_vel, choke_groups, volume/enabled/sf2_mode/
        // fixed_velocity/metronome) is not touched at all.
        self.sample_rate = sample_rate;
        for voice in &mut self.voices {
            // Plain Copy-struct rebuild: fresh, inactive voice at the new SR.
            voice.set_sample_rate(sample_rate);
        }
        // Click state is transient (<30 ms) and SR-dependent — drop it.
        self.click_phase = 0.0;
        self.click_phase_inc = 0.0;
        self.click_env = 0.0;
        self.click_decay = 0.0;
        // Stale choke holders are reset (panic-path rule, was part of the dance).
        self.group_last_note = [0u8; NUM_CHOKE_GROUPS];
    }

    /// Translate an incoming pad note to its target kit note.
    /// The remap table holds full target notes (default: identity 36..=51), so
    /// SF2 kits can be played over their full sample range (30..=55).  Incoming
    /// notes outside 36..=51 pass through unchanged.
    pub fn remapped_note(&self, note: u8) -> u8 {
        match note.wrapping_sub(DRUM_NOTE_BASE) {
            i if (i as usize) < NUM_DRUM_SLOTS => self.remap[i as usize],
            _ => note,
        }
    }

    /// Per-pad velocity override for an incoming pad note.  Values outside
    /// 36..=51 pass through; 0 override = passthrough.
    pub fn pad_velocity(&self, note: u8, vel: u8) -> u8 {
        match note.wrapping_sub(DRUM_NOTE_BASE) {
            i if (i as usize) < NUM_DRUM_SLOTS && self.pad_vel[i as usize] > 0 => {
                self.pad_vel[i as usize]
            }
            _ => vel,
        }
    }

    /// Load pad-velocity overrides from config (short vecs padded with 0 = Off,
    /// long truncated, values clamped to 127).
    pub fn apply_pad_vel_vec(&mut self, v: &[u8]) {
        for (i, vel) in self.pad_vel.iter_mut().enumerate() {
            *vel = v.get(i).copied().unwrap_or(0).min(127);
        }
    }

    /// SF2 choke: returns the previous note held by this note's choke group
    /// (0 = none) and records `note` as the new holder.  The caller sends a
    /// MIDI note-off for the returned note to the SF2 channel before the
    /// note-on.  Notes outside the kit range 30..=55 return 0.  DSP choke is
    /// handled inside trigger_slot and does not use this.
    pub fn sf2_choke_take(&mut self, note: u8) -> u8 {
        if !(KIT_NOTE_LO..=KIT_NOTE_HI).contains(&note) { return 0; }
        let i = (note - KIT_NOTE_LO) as usize;
        if i >= self.choke_groups.len() { return 0; }
        let g = self.choke_groups[i] as usize;
        if g == 0 || g > NUM_CHOKE_GROUPS { return 0; } // latent OOB panic на RT (audit rhythm #8)
        let prev = self.group_last_note[g - 1];
        self.group_last_note[g - 1] = note;
        prev
    }

    /// Clear choke state (AllNotesOff / panic paths).
    pub fn reset_choke_state(&mut self) {
        self.group_last_note = [0u8; NUM_CHOKE_GROUPS];
    }

    /// Install a per-kit choke table (SF2 path), indexed note-30. Also clears group state.
    pub fn set_choke_groups(&mut self, t: &[u8; 26]) {
        self.choke_groups = *t;
        self.group_last_note = [0u8; NUM_CHOKE_GROUPS];
    }

    /// Load a remap table from config (short vecs padded with identity notes,
    /// long truncated, values clamped to the kit range 30..=55).
    pub fn apply_remap_vec(&mut self, v: &[u8]) {
        for (i, slot) in self.remap.iter_mut().enumerate() {
            let ident = DRUM_NOTE_BASE + i as u8;
            *slot = v.get(i).copied().unwrap_or(ident).clamp(30, 55);
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: u8) {
        if note < DRUM_NOTE_BASE || note > DRUM_NOTE_BASE + NUM_DRUM_SLOTS as u8 - 1 {
            return;
        }
        let slot = (note - DRUM_NOTE_BASE) as usize;
        let velocity = if self.fixed_velocity { 127 } else { velocity };
        let vel = velocity as f32 / 127.0;
        self.trigger_slot(slot, vel);
    }

    pub fn note_off(&mut self, _note: u8) {
        // Most drum sounds are one-shot, ignore note-off
    }

    fn trigger_slot(&mut self, slot: usize, velocity: f32) {
        if slot >= NUM_DRUM_SLOTS { return; }

        // Choke group: kill other voices in same group
        let group = CHOKE_GROUPS[slot];
        if group > 0 {
            let fade = self.sample_rate * 0.003; // 3ms fade
            for (i, (voice, &choke)) in self.voices.iter_mut().zip(CHOKE_GROUPS.iter()).enumerate() {
                if i != slot && choke == group && voice.is_active() {
                    voice.kill_fade(fade);
                }
            }
        }

        let params = &self.params[slot];
        match &mut self.voices[slot] {
            DrumVoice::Kick(v) => v.trigger(velocity, params),
            DrumVoice::Snare(v) => v.trigger(velocity, params),
            DrumVoice::Metal(v) => {
                // Different decay for closed/open HH, crash, ride
                let decay_time = match slot {
                    6 => 0.05,   // Closed HH: 50ms
                    8 => 0.04,   // Pedal HH: 40ms
                    10 => 0.4,   // Open HH: 400ms
                    13 => 2.0,   // Crash: 2s
                    15 => 0.8,   // Ride: 800ms
                    _ => 0.3,
                };
                v.trigger(velocity, decay_time, params);
            }
            DrumVoice::Clap(v) => v.trigger(velocity, params),
            DrumVoice::Tom(v) => {
                let base_freq = TOM_FREQS.iter()
                    .find(|(i, _)| *i == slot)
                    .map(|(_, f)| *f)
                    .unwrap_or(150.0);
                v.trigger(velocity, base_freq, params);
            }
            DrumVoice::Click(v) => v.trigger(velocity, params),
        }
    }

    /// Returns (left, right) stereo pair.
    #[inline]
    /// Returns (left, right) audio and any sequencer triggers for SF2 routing.
    pub fn tick(&mut self) -> ((f32, f32), DrumTriggers) {
        let empty_triggers = DrumTriggers { triggers: [(0, 0); NUM_DRUM_SLOTS], count: 0 };
        // Report current sequencer state even when the engine is disabled:
        // DrumSeqPlay toggles sequencer.playing regardless, and the GUI
        // indicators must not freeze on the last enabled-frame values.
        // (The post-tick store below still runs on the enabled path — moving
        // it here would lag the step atom by one block and break beat-flash.)
        self.step_atom.store(self.sequencer.current_step, Ordering::Relaxed);
        self.play_atom.store(self.sequencer.playing as u8, Ordering::Relaxed);
        self.rec_atom.store(self.sequencer.recording as u8, Ordering::Relaxed);
        if !self.enabled { return ((0.0, 0.0), empty_triggers); }

        // Process sequencer
        let prev_step = self.sequencer.current_step;
        let triggers = self.sequencer.tick(self.sample_rate);
        self.step_atom.store(self.sequencer.current_step, Ordering::Relaxed);
        self.play_atom.store(self.sequencer.playing as u8, Ordering::Relaxed);
        self.rec_atom.store(self.sequencer.recording as u8, Ordering::Relaxed);

        // Metronome: the sequencer has already advanced past the step that
        // just fired, so `prev_step` is the step that sounded. Fire a click on
        // every beat boundary (step % 4 == 0), accent on step 0.
        let beat_boundary = if self.sequencer.patterns[self.sequencer.current_pattern as usize].length <= 1 {
            self.sequencer.step_wrapped // length-1: current_step не меняется, смотрим сам перенос фазы
        } else {
            self.sequencer.current_step != prev_step
        };
        if self.metronome && self.sequencer.playing && beat_boundary {
            let fired = prev_step;
            if fired.is_multiple_of(4) {
                let accent = fired == 0;
                self.click_phase = 0.0;
                self.click_phase_inc = TAU
                    * if accent { CLICK_FREQ_ACCENT } else { CLICK_FREQ_BEAT }
                    / self.sample_rate;
                self.click_env = if accent { CLICK_GAIN_ACCENT } else { CLICK_GAIN_BEAT };
                self.click_decay = decay_coeff(CLICK_LEN_S, self.sample_rate);
            }
        }

        let mut sf2_triggers = DrumTriggers { triggers: [(0, 0); NUM_DRUM_SLOTS], count: 0 };

        for (slot, &(fire, vel)) in triggers.iter().enumerate() {
            if fire > 0 {
                if self.slot_mutes[slot] { continue; } // mute: слот молчит
                if self.sf2_mode {
                    sf2_triggers.triggers[sf2_triggers.count] = (slot as u8, vel);
                    sf2_triggers.count += 1;
                } else {
                    self.trigger_slot(slot, vel as f32 / 127.0);
                }
            }
        }

        // Mix all voices (DSP — produces sound only when not in sf2_mode)
        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;
        if !self.sf2_mode {
            for i in 0..NUM_DRUM_SLOTS {
                let sample = self.voices[i].tick();
                if sample.abs() < 0.00001 { continue; }
                let level = self.params[i].level;
                let pan = self.params[i].pan;
                let s = sample * level;
                out_l += s * (0.5 - pan * 0.5).sqrt();
                out_r += s * (0.5 + pan * 0.5).sqrt();
            }
        }
        // Metronome click: per-sample decaying sine (both DSP and SF2 modes).
        let mut click = 0.0_f32;
        if self.click_env > 0.0 {
            click = self.click_phase.sin() * self.click_env;
            self.click_phase += self.click_phase_inc;
            self.click_phase -= self.click_phase.floor();
            self.click_env *= self.click_decay;
            if self.click_env < 0.001 { self.click_env = 0.0; }
        }

        let vol = self.volume * self.volume; // perceptual curve
        ((out_l * vol + click * vol, out_r * vol + click * vol), sf2_triggers)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seq() -> StepSequencer {
        let mut s = StepSequencer::new();
        // mark one step so roundtrips are observable
        s.patterns[0].steps[0][0].velocity = 100;
        s
    }

    #[test]
    fn undo_redo_roundtrip() {
        let mut s = seq();
        s.save_snapshot();
        s.patterns[0].steps[0][0].velocity = 0; // destructive edit
        s.undo();
        assert_eq!(s.patterns[0].steps[0][0].velocity, 100, "undo restores");
        assert!(s.redo_available(), "undo arms redo");
        s.redo();
        assert_eq!(s.patterns[0].steps[0][0].velocity, 0, "redo re-applies the edit");
        assert!(s.undo_available(), "redo re-arms undo");
        assert!(!s.redo_available(), "single level: redo consumed");
        s.undo();
        assert_eq!(s.patterns[0].steps[0][0].velocity, 100);
        assert!(s.redo_available());
    }

    #[test]
    fn redo_without_undo_is_noop() {
        let mut s = seq();
        s.redo();
        assert_eq!(s.patterns[0].steps[0][0].velocity, 100);
        assert!(!s.redo_available(), "no pending undo -> no redo");
    }

    #[test]
    fn destructive_op_invalidates_redo() {
        let mut s = seq();
        s.save_snapshot();
        s.undo();
        assert!(s.redo_available());
        s.save_snapshot(); // new destructive op
        assert!(!s.redo_available(), "stale redo must not resurrect old patterns");
        s.clear_pattern();
        assert!(!s.redo_available(), "clear_pattern must not create redo");
    }

    #[test]
    fn redo_atom_tracks_snapshot() {
        let mut s = StepSequencer::new();
        assert!(!s.redo_available());
        s.save_snapshot();
        s.undo();
        assert!(s.redo_available());
        s.redo();
        assert!(!s.redo_available(), "redo consumed");
    }

    // -- #32 Phase 5: quantized pattern switch + chaining (TC-A1..A3) -------

    const SR: f32 = 48000.0;

    /// Advance exactly `n` step boundaries: bpm 60000 at 48 kHz means
    /// 48000*60/(60000*4) = 12 samples per step.
    fn advance(s: &mut StepSequencer, n: usize) {
        for _ in 0..n * 12 { s.tick(SR); }
    }

    fn running() -> StepSequencer {
        let mut s = seq();
        s.playing = true;
        s.bpm = 60000.0;
        s
    }

    /// TC-A1: a pending pattern applies ONLY at the wrap to step 0, never
    /// mid-bar.
    #[test]
    fn tc_a1_pending_pattern_applies_at_boundary_not_immediately() {
        let mut s = running();
        advance(&mut s, 3);
        assert_eq!(s.current_step, 3, "sanity: mid-bar");
        s.queue_pattern(1);
        assert_eq!(s.current_pattern, 0, "queued, not applied immediately");
        assert_eq!(s.pattern(), 0);
        advance(&mut s, 1);
        assert_eq!(s.current_pattern, 0, "mid-bar tick must not switch");
        advance(&mut s, 12); // step 4 -> wrap 15 -> 0 on the 12th
        assert_eq!(s.current_step, 0, "sanity: wrapped");
        assert_eq!(s.current_pattern, 1, "applied at the wrap");
        assert_eq!(s.pattern(), 1, "atom mirrors the switch (TC-A3 too)");
    }

    /// TC-A1 edge cases: no clock (stopped) and length-1 patterns have no
    /// observable boundary, so the queue applies immediately — that still
    /// counts as quantized.
    #[test]
    fn tc_a1_pending_applies_immediately_when_stopped_or_length1() {
        let mut s = seq();
        s.queue_pattern(2);
        assert_eq!(s.current_pattern, 2, "stopped: no clock, no boundary");
        let mut s = running();
        s.patterns[0].length = 1; // current pattern has no real boundary
        s.queue_pattern(2);
        assert_eq!(s.current_pattern, 2, "length-1: wrap never fires, apply now");
        assert_eq!(s.pattern(), 2);
        // And a length-1 pattern never flips the chain either.
        s.patterns[2].length = 1; // current pattern has no real boundary
        s.chain_toggle(5);
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 2, "length-1: no wrap -> chain stays");
    }

    /// TC-A2: chain plays the marked patterns in order, cyclically.
    #[test]
    fn tc_a2_chain_plays_marked_patterns_in_order() {
        let mut s = running();
        s.chain_toggle(1);
        s.chain_toggle(3);
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 1, "first marked after 0");
        assert_eq!(s.pattern(), 1);
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 3, "next marked after 1");
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 1, "wraps around cyclically");
    }

    /// TC-A2 negative: chain enabled but empty (nothing marked) -> stay.
    #[test]
    fn tc_a2_empty_chain_stays_on_current() {
        let mut s = running();
        s.set_chain(true);
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 0, "no marked patterns -> stay");
    }

    /// A queued switch wins over the chain once, then the chain resumes from
    /// the new current pattern.
    #[test]
    fn tc_a2_pending_wins_over_chain_once() {
        let mut s = running();
        s.chain_toggle(1);
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 1);
        s.queue_pattern(6);
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 6, "pending beats chain");
        advance(&mut s, 16);
        assert_eq!(s.current_pattern, 1, "chain resumes: first marked after 6");
    }

    /// TC-A3: the atom never disagrees with current_pattern after chain
    /// switches — the GUI mirror reads only the atom.
    #[test]
    fn tc_a3_pattern_atom_syncs_after_chain_switch() {
        let mut s = running();
        for _ in 0..20 {
            advance(&mut s, 16);
        }
        assert_eq!(s.pattern(), s.current_pattern);
        s.chain_toggle(5);
        s.chain_toggle(7);
        for _ in 0..10 {
            advance(&mut s, 16);
            assert_eq!(s.pattern(), s.current_pattern);
        }
    }
}

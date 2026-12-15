//! Settings, help, feedback, and utility UI methods.

use std::sync::LazyLock;
use std::collections::BTreeMap;

use eframe::egui;

use crate::preset::{self, Patch};
use crate::midi;
use crate::synth::{ControlEvent, ParamFeedback, PatchParams};
use super::{App, ToastKind, BUFFER_SIZES, buffer_label, scan_sf2_files, sf2_dir, theme};
use super::keyboard::{PAD_BOT_NOTES, PAD_TOP_NOTES};

/// Default parameter values for double-click reset.
static DEFAULT_PARAMS: LazyLock<BTreeMap<String, f32>> = LazyLock::new(|| PatchParams::default().to_map());

impl App {
    pub(super) fn draw_pad_perf_window(&mut self, ctx: &egui::Context) {
        let mut open = self.perf_ui.show_pad_perf;
        // Same layout as keyboard pads: 2 rows x 8 columns
        // Top (cyan):  E1(40) F1(41) F#1(42) G1(43)  C2(48) C#2(49) D2(50) D#2(51)
        // Bot (pink):  C1(36) C#1(37) D1(38) D#1(39) G#1(44) A1(45) A#1(46) B1(47)
        const TOP_COLOR: egui::Color32 = theme::PAD_PERF_TOP;
        const BOT_COLOR: egui::Color32 = theme::PAD_PERF_BOT;
        const EMPTY_COLOR: egui::Color32 = theme::BG_PAD_EMPTY;

        // Обёртка modal::ModalWindow: Esc-стек (с гейтом popup'ов — здесь
        // есть popup выбора перфа), константный Id окна.
        // footer_done(false): окно закрывается Esc/✕.
        super::modal::ModalWindow::new(
            ctx, "pad_perf", "Pad Performances", &mut open, 700.0,
        )
        .footer_done(false)
        .resizable(false)
        .show(|ui| {
                ui.label(egui::RichText::new("Tap pad to switch perf. Click cell to assign. Right-click to clear.")
                    .small().weak());
                ui.add_space(theme::SP_SM);

                let pad_w = 80.0_f32;
                let pad_h = 52.0_f32;
                let gap = 3.0_f32;

                for (row_notes, row_color) in [(&PAD_TOP_NOTES[..], TOP_COLOR), (&PAD_BOT_NOTES[..], BOT_COLOR)] {
                    ui.horizontal(|ui| {
                        for &note in row_notes {
                            let idx = (note - 36) as usize;
                            let vel = self.core_state_ui.pad_state[note as usize].load(std::sync::atomic::Ordering::Relaxed);
                            let pressed = vel > 0;
                            let has_perf = self.perf_ui.pad_perf_map[idx].is_some();

                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(pad_w, pad_h), egui::Sense::click(),
                            );
                            let painter = ui.painter_at(rect);

                            // Background
                            let bg = if has_perf {
                                if pressed {
                                    egui::Color32::from_rgb(
                                        (row_color.r() as u16 + 70).min(255) as u8,
                                        (row_color.g() as u16 + 70).min(255) as u8,
                                        (row_color.b() as u16 + 70).min(255) as u8,
                                    )
                                } else {
                                    row_color
                                }
                            } else if pressed {
                                theme::BG_PAD_PRESSED_EMPTY
                            } else {
                                EMPTY_COLOR
                            };

                            painter.rect_filled(rect, 4.0, bg);
                            if pressed {
                                painter.rect_stroke(rect, 4.0, egui::Stroke::new(2.0, egui::Color32::WHITE), egui::StrokeKind::Outside);
                            }

                            // Performance name inside (чёрный на светлом пэде:
                            // белый был 3.14:1 на бирюзовом при 11px — аудит п.5)
                            let full_name = self.perf_ui.pad_perf_map[idx].clone();
                            if let Some(ref name) = full_name {
                                let display: String = name.chars().take(10).collect();
                                painter.text(
                                    rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    display,
                                    egui::FontId::proportional(11.0),
                                    egui::Color32::BLACK,
                                );
                            }

                            // Полное имя по hover (M3: эллипсис без tooltip недопустим);
                            // переприсвоение — on_hover_text потребляет response
                            let response = response.on_hover_text(full_name
                                .unwrap_or_else(|| "empty — click to assign".to_string()));

                            // Left click: combo popup to pick perf
                            let popup_id = ui.id().with(format!("pad_popup_{note}"));
                            if response.clicked() {
                                ui.memory_mut(|m| m.toggle_popup(popup_id));
                            }
                            // Right click: clear
                            if response.secondary_clicked() {
                                self.perf_ui.pad_perf_map[idx] = None;
                            }

                            egui::popup_below_widget(ui, popup_id, &response, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                                ui.set_min_width(140.0);
                                if ui.selectable_label(self.perf_ui.pad_perf_map[idx].is_none(), "--- (clear)").clicked() {
                                    self.perf_ui.pad_perf_map[idx] = None;
                                }
                                for (name, _) in &self.perf_ui.perf_list {
                                    let active = self.perf_ui.pad_perf_map[idx].as_deref() == Some(name.as_str());
                                    if ui.selectable_label(active, name).clicked() {
                                        self.perf_ui.pad_perf_map[idx] = Some(name.clone());
                                    }
                                }
                            });
                        }
                    });
                    ui.add_space(gap);
                }

                ui.add_space(theme::SP_XS);
            });
        if self.perf_ui.show_pad_perf && !open {
            // Window closing (✕ или Esc — один путь через shell) — save pad map
            self.save_global_to_config();
        }
        self.perf_ui.show_pad_perf = open;
    }

    pub(super) fn draw_help(&mut self, ctx: &egui::Context) {
        let mut open = self.misc_ui.show_help;
        // Обёртка modal::ModalWindow: Esc-стек, константный Id окна.
        // footer_done(false): окно закрывается Esc/✕. Заголовок окна = название
        // карты; дубль-heading внутри убран.
        super::modal::ModalWindow::new(
            ctx, "cc_map", "SMK-37 Controller Map", &mut open, 420.0,
        )
        .footer_done(false)
        .resizable(false)
        .show(|ui| {
            egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                // Preset-scoped bindings
                ui.strong("Preset (reset on patch change, pickup mode)");
                egui::Grid::new("cc_help_preset")
                    .num_columns(3)
                    .spacing([16.0, 2.0])
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Control"); ui.strong("CC"); ui.strong("Parameter"); ui.end_row();
                        for (cc, binding) in self.core_state_ui.cc_map.bindings.iter().enumerate().filter_map(|(i, b)| b.map(|b| (i as u8, b))) {
                            if binding.scope == crate::cc_map::ParamScope::Patch {
                                let ctrl = crate::cc_map::cc_to_control_name(cc);
                                let label = crate::cc_map::find_param_meta(binding.param_key)
                                    .map(|m| m.label).unwrap_or("?");
                                ui.label(format!("{ctrl} (CC{cc})")); ui.label(""); ui.label(label); ui.end_row();
                            }
                        }
                    });

                ui.add_space(theme::SP_MD);

                // Global bindings
                ui.strong("Global (persist across patch changes)");
                egui::Grid::new("cc_help_global")
                    .num_columns(3)
                    .spacing([16.0, 2.0])
                    .striped(true)
                    .show(ui, |ui| {
                        ui.strong("Control"); ui.strong("CC"); ui.strong("Parameter"); ui.end_row();
                        // F1 is the sustain pedal: CC64 is never bound as a
                        // parameter, so list it explicitly.
                        ui.label("F1 (CC64)"); ui.label(""); ui.label("Sustain (hold notes)"); ui.end_row();
                        for (cc, binding) in self.core_state_ui.cc_map.bindings.iter().enumerate().filter_map(|(i, b)| b.map(|b| (i as u8, b))) {
                            if binding.scope == crate::cc_map::ParamScope::Global {
                                let ctrl = crate::cc_map::cc_to_control_name(cc);
                                let label = crate::cc_map::find_param_meta(binding.param_key)
                                    .map(|m| m.label).unwrap_or("?");
                                ui.label(format!("{ctrl} (CC{cc})")); ui.label(""); ui.label(label); ui.end_row();
                            }
                        }
                    });

                ui.add_space(theme::SP_MD);
                ui.separator();
                ui.label("Preset knobs use pickup mode: after switching presets,");
                ui.label("move the knob past the current value to start controlling.");
            });
        });
        self.misc_ui.show_help = open;
    }

    /// Recreate audio engine + stream after device disconnect.
    /// Creates a new SynthEngine, ring buffers, and AudioBackend.
    /// Updates all shared atoms and producers in the GUI.
    pub(super) fn reconnect_audio(&mut self) -> anyhow::Result<()> {
        use crate::synth;

        // Snapshot looper content from the display shadow BEFORE the old
        // engine (which owns the recorder) is dropped with the dead stream.
        let looper_snap: Vec<crate::synth::looper::LooperEventSnapshot>;
        let looper_len_ticks: u32;
        // Snapshot ticks are sample counts in the OLD engine's rate; the new
        // device may run at a different one (self.core_state_ui.sample_rate is only updated
        // to the new actual rate further down).
        let looper_old_sr: u32 = self.core_state_ui.sample_rate;
        {
            let mut snap = Vec::new();
            let mut len_ticks = 0u32;
            if let Ok(d) = self.looper_ui.looper_display.lock() {
                len_ticks = d.loop_length_ticks;
                if len_ticks > 0 {
                    let inv_len = len_ticks as f32;
                    snap = d.events.iter().map(|e| crate::synth::looper::LooperEventSnapshot {
                        tick: (e.position * inv_len) as u32,
                        note: e.note,
                        velocity: e.velocity,
                        layer_id: e.layer_id,
                        part_id: e.part_id,
                    }).collect();
                }
            }
            looper_snap = snap;
            looper_len_ticks = len_ticks;
        }

        // Drop old audio backend (dead stream + old synth engine)
        self.audio_reconnect_ui._audio_handle = None;

        // Rebuild on the ORIGINAL configured host (PR #9), not the default
        // host: if the app runs under JACK, default_host() is PipeWire and
        // the rebuilt stream never runs its callback (dead audio). Same
        // source of truth as init_common — config.audio.backend, matched
        // case-insensitively against the available host list.
        #[cfg(not(target_os = "android"))]
        let host_id = {
            let hosts = crate::audio::available_hosts();
            let idx = hosts
                .iter()
                .position(|(_, n)| n.eq_ignore_ascii_case(&self.core_state_ui.config.audio.backend))
                .unwrap_or(0);
            hosts.get(idx).map(|(id, _)| *id).unwrap_or_else(|| cpal::default_host().id())
        };
        #[cfg(target_os = "android")]
        let host_id = cpal::default_host().id();
        let sr = self.core_state_ui.sample_rate;

        // New ring buffers
        let (midi_tx, midi_rx) = rtrb::RingBuffer::<synth::MidiEvent>::new(256);
        // Must match the capacity in init_common — see the note there.
        let (ctrl_tx, ctrl_rx) = rtrb::RingBuffer::<synth::ControlEvent>::new(512);
        let (feedback_tx, feedback_rx) = rtrb::RingBuffer::<synth::ParamFeedback>::new(64);

        // Swap MIDI producer inside SharedMidiTx (for JNI bridge on Android)
        if let Ok(mut guard) = self.audio_reconnect_ui.midi_tx_shared.lock() {
            *guard = midi_tx;
        }

        // New trash queues for the new engine and callback. The old ones are
        // replaced below; anything still in them belonged to the dead stream
        // and is freed when the old receivers drop.
        let (engine_trash_tx, engine_trash_rx) = crate::trash::channel();
        let (cb_trash_tx, cb_trash_rx) = crate::trash::channel();

        // New synth engine
        let mut engine = synth::SynthEngine::new(sr as f32);
        engine.set_patches(self.core_state_ui.patches.clone());
        engine.set_feedback_tx(feedback_tx);
        engine.set_trash_tx(engine_trash_tx);
        engine.set_program_change_atom(self.core_state_ui._program_change_atom.clone());

        // Update shared atoms (ST1: один пулл вместо 17)
        let h = engine.handles();
        self.drum_seq_ui.drum_step_atom = h.drum_step_atom;
        self.drum_seq_ui.drum_play_atom = h.drum_play_atom;
        self.drum_seq_ui.drum_rec_atom = h.drum_rec_atom;
        // Fresh engine: chain state is live-only (not persisted).
        self.drum_seq_ui.drum_pattern_atom = h.drum_pattern_atom;
        self.drum_seq_ui.drum_chain_on = false;
        self.drum_seq_ui.drum_chain_mask = 0;
        self.drum_seq_ui.drum_undo_atom = h.drum_undo_atom;
        self.drum_seq_ui.drum_redo_atom = h.drum_redo_atom;
        self.looper_ui.looper_atoms = h.looper_atoms;
        self.looper_ui.looper_display = h.looper_display;
        self.transport_ui.seq_target_atom = h.seq_target_atom;
        self.core_state_ui.active_part_atom = h.active_part_atom;
        self.core_state_ui.sustain_atom = h.sustain_atom;
        self.looper_ui.master_rec_state = h.master_rec_state_atom;
        self.looper_ui.master_rec_cycle = h.master_rec_cycle_atom;
        self.pitch_seq_ui.pitch_seq_step_atoms = h.pitch_seq_step_atoms;
        self.core_state_ui.scope_buf = h.scope_buf;
        self.midi_seq_ui.midi_seq_play_atom = h.midi_seq_play_atom;
        self.midi_seq_ui.midi_seq_pos_atom = h.midi_seq_pos_atom;

        // New audio stream
        let audio_config = crate::audio::AudioConfig {
            host_id,
            sample_rate: sr,
            buffer_size: self.core_state_ui.config.audio.buffer_size,
        };
        let amidi_port = crate::AMIDI_PORT.get().cloned()
            .unwrap_or_else(|| std::sync::Arc::new(crate::amidi::AmidiPort::new()));

        #[cfg(target_os = "android")]
        let audio_paused = crate::AUDIO_PAUSED.get().cloned()
            .unwrap_or_else(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        #[cfg(not(target_os = "android"))]
        let audio_paused = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

        let (audio_backend, actual_sr) = crate::audio::AudioBackend::new(
            audio_config,
            engine,
            midi_rx,
            ctrl_rx,
            crate::audio::AudioShared {
                amidi_port,
                note_state: self.core_state_ui.note_state.clone(),
                pad_state: self.core_state_ui.pad_state.clone(),
                paused: audio_paused,
                trash: cb_trash_tx,
            },
        )?;
        self.audio_reconnect_ui.engine_trash_rx = engine_trash_rx;
        self.audio_reconnect_ui.cb_trash_rx = cb_trash_rx;

        // Update GUI state
        self.audio_reconnect_ui.audio_disconnected = audio_backend.disconnected.clone();
        self.audio_reconnect_ui._audio_handle = Some(audio_backend);
        self.core_state_ui.ctrl_tx = crate::metrics::CountingProducer::new(ctrl_tx);
        self.core_state_ui.feedback_rx = Some(feedback_rx);
        self.core_state_ui.sample_rate = actual_sr;

        // Re-send the entire GUI state, not just the patches. Sending only
        // patches left the fresh engine without global params, soundfonts,
        // drum kit, part ranges, panning and the CC map — unplugging
        // headphones silently reset half the session.
        self.send_initial_presets();
        self.send_full_part_state();
        self.send_cc_map();
        self.send_drum_state();

        if !looper_snap.is_empty() && looper_len_ticks > 0 {
            let n = looper_snap.len();
            let mut events = looper_snap;
            let mut len_ticks = looper_len_ticks;
            // Ticks were recorded at the old sample rate; rescale if the new
            // device runs at a different one (u64 intermediate: 48000 * 192000
            // would overflow u32).
            if looper_old_sr > 0 && looper_old_sr != actual_sr {
                let rescale = |tick: u32| -> u32 {
                    (tick as u64 * actual_sr as u64 / looper_old_sr as u64) as u32
                };
                for e in events.iter_mut() {
                    e.tick = rescale(e.tick);
                }
                len_ticks = rescale(len_ticks);
            }
            match self.core_state_ui.ctrl_tx.push(crate::synth::ControlEvent::LooperRestore {
                events: events.into_boxed_slice(),
                loop_length_ticks: len_ticks,
            }) {
                Ok(()) => log::info!("[reconnect] looper restored: {n} events"),
                Err(_) => log::warn!("[reconnect] looper restore LOST: ring full ({n} events)"),
            }
        }

        // The fresh engine's looper has default mute/solo, but the GUI state
        // (looper_layer_mute / looper_solo_layer) survives the reconnect.
        // Re-push it so the engine matches what the UI shows; layer ids are
        // preserved 1:1 by the restore.
        for (layer, &mute) in self.looper_ui.looper_layer_mute.iter().enumerate() {
            if mute {
                let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::LooperSetLayerMute { layer: layer as u8, mute });
            }
        }
        if let Some(layer) = self.looper_ui.looper_solo_layer {
            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::LooperSetSolo { layer: Some(layer) });
        }
        for (part, &mute) in self.looper_ui.looper_part_mutes.iter().enumerate() {
            if mute {
                let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::LooperSetPartMute { part: part as u8, mute });
            }
        }
        // Record source is live transport state (engine defaults to Mix); the
        // GUI's choice survives the reconnect — re-push it (same pattern as
        // the layer mutes above).
        if !self.looper_ui.looper_source_mix {
            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::LooperSetSource { mix: false });
        }

        log::info!("[reconnect] Audio restarted: {actual_sr}Hz");
        Ok(())
    }

    pub(super) fn drain_feedback(&mut self) {
        let mut param_changes: Vec<(&str, f32)> = Vec::new();
        let mut learned_cc: Option<(u8, &'static str)> = None;
        let mut program: Option<u8> = None;

        if let Some(rx) = &mut self.core_state_ui.feedback_rx {
            while let Ok(fb) = rx.pop() {
                match fb {
                    ParamFeedback::ParamChanged { key, value } => {
                        param_changes.push((key, value));
                    }
                    ParamFeedback::CcReceived { cc } => {
                        if let Some(target) = self.core_state_ui.midi_learn_target.take() {
                            learned_cc = Some((cc, target));
                        }
                    }
                    ParamFeedback::ProgramChanged { program: prog } => {
                        program = Some(prog);
                    }
                    ParamFeedback::DrumStepRecorded { pattern, slot, step, velocity } => {
                        if (pattern as usize) < self.drum_seq_ui.drum_patterns.len() {
                            self.drum_seq_ui.drum_patterns[pattern as usize].steps[slot as usize][step as usize].velocity = velocity;
                        }
                    }
                    ParamFeedback::DrumPatternsSync { patterns } => {
                        // Engine-side undo/redo — the GUI mirror was stale
                        // (notes on screen, silence on playback).
                        // DrumPattern is Copy: copy the array out and return
                        // the box to the engine's sync pool
                        // (ControlEvent::DrumPatternsSyncReturn), so the next
                        // engine-side undo/redo still has a box to send.
                        self.drum_seq_ui.drum_patterns = *patterns;
                        let _ = self.core_state_ui.ctrl_tx.push(
                            ControlEvent::DrumPatternsSyncReturn { patterns },
                        );
                    }
                    ParamFeedback::DrumCleared { pattern } => {
                        if (pattern as usize) < self.drum_seq_ui.drum_patterns.len() {
                            self.drum_seq_ui.drum_patterns[pattern as usize].steps =
                                [[Default::default(); 16]; 16];
                        }
                    }
                    ParamFeedback::PickupPending { key, cc_position } => {
                        self.core_state_ui.pickup_indicators.insert(key.to_string(), cc_position);
                    }
                    ParamFeedback::PickupDone { key } => {
                        self.core_state_ui.pickup_indicators.remove(key);
                    }
                    ParamFeedback::PartTranspose { part, semitones } => {
                        // Octave indicator: track the ACTIVE part only
                        // (footswitch CC82/83 act on it; row edits of other
                        // parts must not disturb the badge). Flash 600 ms on
                        // a visible change.
                        if part == self.core_state_ui.active_part {
                            if self.transport_ui.octave_display != semitones {
                                self.transport_ui.octave_flash_until = Some(
                                    std::time::Instant::now()
                                        + std::time::Duration::from_millis(600),
                                );
                            }
                            self.transport_ui.octave_display = semitones;
                        }
                    }
                    ParamFeedback::NavigatePress => {
                        self.led_ui.nav_press_time = Some(std::time::Instant::now());
                    }
                    ParamFeedback::NavigateRelease => {
                        if let Some(press_time) = self.led_ui.nav_press_time.take() {
                            let held = press_time.elapsed();
                            if held < std::time::Duration::from_millis(400) {
                                // Short press: toggle keys ↔ drums
                                self.drum_seq_ui.show_drums = !self.drum_seq_ui.show_drums;
                                self.looper_ui.show_looper = false;
                                if !self.drum_seq_ui.show_drums {
                                    self.transport_ui.seq_target_atom.store(1, std::sync::atomic::Ordering::Relaxed);
                                } else {
                                    self.transport_ui.seq_target_atom.store(0, std::sync::atomic::Ordering::Relaxed);
                                }
                            } else {
                                // Long press: toggle pad performance panel
                                self.perf_ui.show_pad_perf = !self.perf_ui.show_pad_perf;
                            }
                        }
                    }
                }
            }
        }

        for (key, value) in param_changes {
            if crate::cc_map::is_global_param(key) {
                // Global params (volume, tone) — don't put in patch
                self.core_state_ui.global_params.insert(key.to_string(), value);
                self.core_state_ui.global_dirty = true;
            } else {
                // Patch params — update all parts
                for layer_state in &mut self.core_state_ui.parts {
                    layer_state.edited_params.insert(key.to_string(), value);
                    layer_state.params_dirty = true;
                }
            }
        }

        if let Some((64, _)) = learned_cc {
            self.show_toast("CC64 is the sustain pedal — not assignable".to_string(), ToastKind::Error);
        }
        let learned_cc = learned_cc.filter(|&(cc, _)| cc != 64);
        if let Some((cc, target)) = learned_cc {
            if let Some(meta) = crate::cc_map::find_param_meta(target) {
                self.core_state_ui.cc_map.bindings[cc as usize] = Some(crate::cc_map::CcBinding {
                    param_key: meta.key,
                    min_val: meta.min,
                    max_val: meta.max,
                    logarithmic: meta.logarithmic,
                    scope: meta.scope,
                });
                self.save_cc_map();
            }
        }

        if let Some(prog) = program {
            if self.core_state_ui.patches.get(prog as usize).is_some() {
                self.core_state_ui.parts[0].patch_idx = prog as usize;
                self.load_edited_params(0);
            }
        }
    }

    pub(super) fn save_cc_map(&mut self) {
        self.core_state_ui.config.cc_map = Some(crate::cc_map::CcMapRaw::from_cc_map(&self.core_state_ui.cc_map));
        self.mark_config_dirty();
        let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetCcMap { map: Box::new(self.core_state_ui.cc_map) });
    }

    pub(super) fn param_slider(&mut self, ui: &mut egui::Ui, key: &str, label: &str, min: f32, max: f32, logarithmic: bool) -> bool {
        self.param_slider_ex(ui, key, label, min, max, logarithmic, "")
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn param_slider_ex(&mut self, ui: &mut egui::Ui, key: &str, label: &str, min: f32, max: f32, logarithmic: bool, suffix: &str) -> bool {
        let part = self.core_state_ui.active_part;
        let mut val = self.core_state_ui.parts[part].edited_params.get(key).copied().unwrap_or(min);

        // Build label with CC number and pickup indicator
        let cc_info = self.core_state_ui.cc_map.bindings.iter().enumerate()
            .find_map(|(cc, b)| b.filter(|b| b.param_key == key).map(|_| cc));
        let pickup = self.core_state_ui.pickup_indicators.get(key).copied();
        let display_label = match (cc_info, pickup) {
            (Some(cc), Some(knob_pos)) => {
                let arrow = if knob_pos < val { "\u{2B07}" } else { "\u{2B06}" }; // ↓ or ↑
                format!("{label} [CC{cc} {arrow}]")
            }
            (Some(cc), None) => format!("{label} [CC{cc}]"),
            _ => label.to_string(),
        };

        let mut slider = egui::Slider::new(&mut val, min..=max)
            .text(&display_label)
            .logarithmic(logarithmic);
        if !suffix.is_empty() {
            slider = slider.suffix(suffix);
        }
        let resp = ui.add(slider).on_hover_text("Double-click to reset to default");
        if resp.drag_started() {
            self.push_undo_snapshot();
        }
        resp.context_menu(|ui| {
            // Show current CC assignment
            if let Some(cc) = cc_info {
                ui.label(format!("Assigned: CC {cc}"));
                ui.separator();
            }
            if ui.button("MIDI Learn").clicked() {
                if let Some(static_key) = crate::cc_map::resolve_key(key) {
                    self.core_state_ui.midi_learn_target = Some(static_key);
                }
                ui.close_menu();
            }
            if let Some(cc) = cc_info {
                if ui.button("Clear MIDI").clicked() {
                    self.core_state_ui.cc_map.bindings[cc] = None;
                    self.save_cc_map();
                    ui.close_menu();
                }
            }
        });
        if resp.double_clicked() {
            if let Some(&default_val) = DEFAULT_PARAMS.get(key) {
                self.push_undo_snapshot();
                self.core_state_ui.parts[part].edited_params.insert(key.into(), default_val);
                return true;
            }
        }
        if resp.changed() {
            self.core_state_ui.parts[part].edited_params.insert(key.into(), val);
            return true;
        }
        false
    }

    pub(super) fn save_as_user_preset(&mut self) {
        let part = self.core_state_ui.active_part;
        let base_name = self.core_state_ui.patches.get(self.core_state_ui.parts[part].patch_idx)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "Custom".to_string());

        let new_name = format!("{base_name} (user)");
        let new_patch = Patch {
            name: new_name.clone(),
            category: "User".to_string(),
            params: self.core_state_ui.parts[part].edited_params.clone(),
            wavetable_file: None,
            wavetable_data: None,
            wavetable_frames: 0,
            wavetable_frame_size: 0,
        };

        if let Ok(_path) = preset::save_patch(&new_patch) {
            self.show_toast("Preset saved", ToastKind::Success);
            // Replace existing preset with same name, or append
            if let Some(idx) = self.core_state_ui.patches.iter().position(|p| p.name == new_patch.name) {
                self.core_state_ui.patches[idx] = new_patch;
                self.core_state_ui.parts[part].patch_idx = idx;
            } else {
                self.core_state_ui.patches.push(new_patch);
                self.core_state_ui.parts[part].patch_idx = self.core_state_ui.patches.len() - 1;
            }
            self.core_state_ui.parts[part].params_dirty = false;
            self.snapshot_preset_and_mark_dirty();
        }
    }

    pub(super) fn draw_settings(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_audio_ui.show_settings;
        // Обёртка modal::ModalWindow: Esc-стек (с гейтом popup'ов — здесь есть
        // ComboBox'ы), константный Id окна. footer_done(false): закрывается Esc/✕.
        super::modal::ModalWindow::new(ctx, "settings", "Settings", &mut open, 500.0)
            .footer_done(false)
            .resizable(false)
            .show(|ui| {
                ui.heading("Audio");

                if self.settings_audio_ui.is_jack {
                    ui.colored_label(
                        theme::TEXT_MUTED,
                        format!("JACK server: {}Hz", self.core_state_ui.sample_rate),
                    );
                    ui.add_space(theme::SP_SM);
                }

                egui::Grid::new("audio_settings")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        #[cfg(not(target_os = "android"))]
                        {
                        ui.label("Backend:");
                        let host_name = self.settings_audio_ui.available_hosts.get(self.settings_audio_ui.selected_host_idx)
                            .map(|(_, n)| *n).unwrap_or("?");
                        let old_idx = self.settings_audio_ui.selected_host_idx;
                        egui::ComboBox::from_id_salt("host")
                            .selected_text(host_name)
                            .show_ui(ui, |ui| {
                                for (i, (_, name)) in self.settings_audio_ui.available_hosts.iter().enumerate() {
                                    ui.selectable_value(&mut self.settings_audio_ui.selected_host_idx, i, *name);
                                }
                            });
                        if self.settings_audio_ui.selected_host_idx != old_idx {
                            self.refresh_sample_rates();
                        }
                        ui.end_row();

                        ui.label("Sample Rate:");
                        egui::ComboBox::from_id_salt("samplerate")
                            .selected_text(format!("{}", self.settings_audio_ui.selected_sample_rate))
                            .show_ui(ui, |ui| {
                                for &rate in &self.settings_audio_ui.supported_sample_rates {
                                    ui.selectable_value(&mut self.settings_audio_ui.selected_sample_rate, rate, format!("{rate} Hz"));
                                }
                            });
                        ui.end_row();
                        }

                        ui.label("Buffer Size:");
                        egui::ComboBox::from_id_salt("buffer")
                            .selected_text(buffer_label(self.settings_audio_ui.selected_buffer_size))
                            .show_ui(ui, |ui| {
                                for &size in BUFFER_SIZES {
                                    let label = if size == 0 {
                                        "Default".to_string()
                                    } else {
                                        let ms = size as f32 / self.settings_audio_ui.selected_sample_rate as f32 * 1000.0;
                                        format!("{size} ({ms:.1}ms)")
                                    };
                                    ui.selectable_value(&mut self.settings_audio_ui.selected_buffer_size, size, label);
                                }
                            });
                        ui.end_row();
                    });

                ui.add_space(theme::SP_SM);
                // Restart-required — состояние (настройки ≠ активные), а не
                // событие: один persistent-баннер, никакого toast. Backend
                // тоже требует рестарта — включён в сравнение.
                #[cfg(not(target_os = "android"))]
                let pending_backend = self
                    .settings_audio_ui.available_hosts
                    .get(self.settings_audio_ui.selected_host_idx)
                    .map(|(_, name)| self.core_state_ui.config.audio.backend != *name)
                    .unwrap_or(false);
                #[cfg(target_os = "android")]
                let pending_backend = false; // нет выбора backend на android
                let pending = pending_backend
                    || self.settings_audio_ui.selected_sample_rate != self.core_state_ui.config.audio.sample_rate
                    || self.settings_audio_ui.selected_buffer_size != self.core_state_ui.config.audio.buffer_size;
                if pending {
                    ui.colored_label(theme::TEXT_WARN, "Restart required to apply audio changes.");
                }
                if ui.button("Save Audio Settings").clicked() {
                    #[cfg(not(target_os = "android"))]
                    if let Some((_, host_name)) = self.settings_audio_ui.available_hosts.get(self.settings_audio_ui.selected_host_idx) {
                        self.core_state_ui.config.audio.backend = host_name.to_string();
                        self.core_state_ui.config.audio.sample_rate = self.settings_audio_ui.selected_sample_rate;
                        self.core_state_ui.config.audio.buffer_size = self.settings_audio_ui.selected_buffer_size;
                        self.snapshot_preset_and_mark_dirty();
                    }
                    #[cfg(target_os = "android")]
                    {
                        self.core_state_ui.config.audio.sample_rate = self.settings_audio_ui.selected_sample_rate;
                        self.core_state_ui.config.audio.buffer_size = self.settings_audio_ui.selected_buffer_size;
                        self.snapshot_preset_and_mark_dirty();
                    }
                }
                ui.separator();
                // Ручной реконнект: смена default-sink (наушники↔HDMI) в
                // PipeWire не видна cpal-JACK-клиенту (перестройка графа вне
                // клиента) — poller pactl ловит её, кнопка = страховка.
                if ui.button("Reconnect Audio").on_hover_text(
                    "Rebuild the audio stream (device switch, stuck sound)")
                    .clicked()
                {
                    match self.reconnect_audio() {
                        Ok(()) => {
                            self.audio_reconnect_ui.audio_watch.on_success();
                            self.audio_reconnect_ui.audio_device_name = self.audio_reconnect_ui._audio_handle.as_ref()
                                .and_then(|b| b.device_name.clone());
                            if let Some(b) = self.audio_reconnect_ui._audio_handle.as_ref() {
                                self.audio_reconnect_ui.audio_host_id = b.host_id;
                            }
                            self.show_toast("Audio reconnected", ToastKind::Success);
                        }
                        Err(e) => self.show_toast(format!("Reconnect failed: {e}"), ToastKind::Error),
                    }
                }

                ui.add_space(theme::SP_SM);
                // Per-engine loudness trims. Matching out of the box is carried
                // by the measured SF2 calibration gain (SF2_CAL_GAIN); these
                // are the user's fine adjustments, persisted in config.audio.
                egui::Grid::new("trim_settings")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("DSP trim:");
                        let mut dsp_db = self.core_state_ui.config.audio.dsp_trim_db;
                        if ui.add(egui::Slider::new(&mut dsp_db, -12.0..=12.0)
                            .step_by(0.5).suffix(" dB")).changed() {
                            self.core_state_ui.config.audio.dsp_trim_db = dsp_db;
                            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetDspTrim { db: dsp_db });
                            self.snapshot_preset_and_mark_dirty();
                        }
                        ui.end_row();

                        ui.label("SF2 trim:");
                        let mut sf2_db = self.core_state_ui.config.audio.sf2_trim_db;
                        if ui.add(egui::Slider::new(&mut sf2_db, -12.0..=12.0)
                            .step_by(0.5).suffix(" dB")).changed() {
                            self.core_state_ui.config.audio.sf2_trim_db = sf2_db;
                            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetSf2Trim { db: sf2_db });
                            self.snapshot_preset_and_mark_dirty();
                        }
                        ui.end_row();
                    });

                ui.add_space(theme::SP_LG);
                ui.heading("MIDI");

                // Два dropdown'а (привычный вид старого «Port:»): клавиатура
                // и футсвич подключаются ОДНОВРЕМЕННО (мультипорт-бэкенд).
                // Клавиатура → port_names[0], футсвич → port_names[1].
                // Смена = diff-коннект через apply_midi_changes.
                let kb_before = self.settings_audio_ui.selected_midi_port.clone();
                let fs_before = self.settings_audio_ui.selected_footswitch_port.clone();
                if self.settings_audio_ui.midi_port_names.is_empty() {
                    ui.colored_label(theme::TEXT_SECONDARY, "(no MIDI inputs found)");
                }
                egui::Grid::new("midi_settings")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("MIDI In:");
                        let kb_label = kb_before.clone().unwrap_or_else(|| "(none)".to_string());
                        egui::ComboBox::from_id_salt("midi_port")
                            .selected_text(&kb_label)
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                let none_val: Option<String> = None;
                                ui.selectable_value(&mut self.settings_audio_ui.selected_midi_port, none_val, "(none)");
                                for name in &self.settings_audio_ui.midi_port_names {
                                    ui.selectable_value(&mut self.settings_audio_ui.selected_midi_port, Some(name.clone()), name.as_str());
                                }
                            });
                        ui.end_row();

                        ui.label("Footswitch MIDI In:");
                        let fs_label = fs_before.clone().unwrap_or_else(|| "(none)".to_string());
                        egui::ComboBox::from_id_salt("fs_midi_port")
                            .selected_text(&fs_label)
                            .width(280.0)
                            .show_ui(ui, |ui| {
                                let none_val: Option<String> = None;
                                ui.selectable_value(&mut self.settings_audio_ui.selected_footswitch_port, none_val, "(none)");
                                for name in &self.settings_audio_ui.midi_port_names {
                                    ui.selectable_value(&mut self.settings_audio_ui.selected_footswitch_port, Some(name.clone()), name.as_str());
                                }
                            });
                        ui.end_row();
                    });
                let midi_sel_changed =
                    self.settings_audio_ui.selected_midi_port != kb_before
                    || self.settings_audio_ui.selected_footswitch_port != fs_before;
                if midi_sel_changed {
                    self.apply_midi_changes();
                }

                ui.horizontal(|ui| {
                    if ui.button("\u{21BB} Refresh").clicked() {
                        self.refresh_midi_ports();
                    }
                    if ui.button("Connect").clicked() {
                        self.apply_midi_changes();
                    }
                });

                ui.add_space(theme::SP_SM);
                // Footswitch (M-Vave Chocolate Plus): 4 dropdown'а A-D
                // (CC 80-83); Mute = A+B overlap, фиксирован. Смена =
                // config + push RT-копии + persist.
                ui.heading("Footswitch");
                let mut acts = self.core_state_ui.config.ui.footswitch_actions.clone();
                crate::config::normalize_footswitch_actions(&mut acts);
                let mut acts_changed = false;
                egui::Grid::new("footswitch_actions")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        for (i, label) in ["A (CC80)", "B (CC81)", "C (CC82)", "D (CC83)"].iter().enumerate() {
                            ui.label(*label);
                            let sel = acts[i].clone();
                            egui::ComboBox::from_id_salt(format!("fs_action_{i}"))
                                .selected_text(&sel)
                                .width(140.0)
                                .show_ui(ui, |ui| {
                                    for name in crate::config::FOOTSWITCH_ACTIONS {
                                        if ui.selectable_label(*name == sel, name).clicked() {
                                            acts[i] = name.to_string();
                                            acts_changed = true;
                                        }
                                    }
                                });
                            ui.end_row();
                        }
                    });
                ui.colored_label(theme::TEXT_SECONDARY, "Mute = A+B (нажми обе вместе)");
                if acts_changed {
                    self.core_state_ui.config.ui.footswitch_actions = acts;
                    let ids = crate::config::footswitch_action_ids(&self.core_state_ui.config.ui);
                    let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetFootswitchActions(ids));
                    self.mark_config_dirty();
                }

                // SF2 SoundFont section
                ui.add_space(theme::SP_LG);
                ui.heading("SoundFont (SF2)");

                // Keys SF2
                ui.horizontal(|ui| {
                    let current = if self.sf2_ui.sf2_keys_loaded_name.is_empty() {
                        "(none)".to_string()
                    } else {
                        self.sf2_ui.sf2_keys_loaded_name.clone()
                    };
                    ui.label("Keys:");
                    egui::ComboBox::from_id_salt("sf2_keys_file")
                        .selected_text(&current)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(self.sf2_ui.sf2_keys_selected.is_none(), "(none)").clicked() {
                                self.sf2_ui.sf2_keys_selected = None;
                            }
                            for (i, (name, _)) in self.sf2_ui.sf2_file_list.iter().enumerate() {
                                if ui.selectable_label(self.sf2_ui.sf2_keys_selected == Some(i), name).clicked() {
                                    self.sf2_ui.sf2_keys_selected = Some(i);
                                }
                            }
                        });
                    // While a worker parse is in flight the button shows
                    // Loading... and ignores clicks — including the "(none)"
                    // unload branch: unloading now would be overwritten by
                    // the late-apply of the in-flight result.
                    let loading = self.sf2_ui.sf2_loading;
                    let label = if loading { "Loading..." } else { "Load" };
                    if !loading && ui.button(label).clicked() {
                        if let Some(idx) = self.sf2_ui.sf2_keys_selected {
                            self.load_sf2_keys(idx);
                        } else {
                            self.unload_sf2_keys();
                        }
                    }
                });

                // Drums SF2
                ui.horizontal(|ui| {
                    let current = if self.sf2_ui.sf2_drums_loaded_name.is_empty() {
                        "(none)".to_string()
                    } else {
                        self.sf2_ui.sf2_drums_loaded_name.clone()
                    };
                    ui.label("Drums:");
                    egui::ComboBox::from_id_salt("sf2_drums_file")
                        .selected_text(&current)
                        .width(220.0)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(self.sf2_ui.sf2_drums_selected.is_none(), "(none)").clicked() {
                                self.sf2_ui.sf2_drums_selected = None;
                            }
                            for (i, (name, _)) in self.sf2_ui.sf2_file_list.iter().enumerate() {
                                if ui.selectable_label(self.sf2_ui.sf2_drums_selected == Some(i), name).clicked() {
                                    self.sf2_ui.sf2_drums_selected = Some(i);
                                }
                            }
                        });
                    // Same loading guard as Keys (shared sf2_loading).
                    let loading = self.sf2_ui.sf2_loading;
                    let label = if loading { "Loading..." } else { "Load" };
                    if !loading && ui.button(label).clicked() {
                        if let Some(idx) = self.sf2_ui.sf2_drums_selected {
                            self.load_sf2_drums(idx);
                        } else {
                            self.unload_sf2_drums();
                        }
                    }
                });

                ui.horizontal(|ui| {
                    if ui.button("\u{21BB} Scan").clicked() {
                        let scan = scan_sf2_files();
                        // An empty list because a directory is unreadable is a
                        // different problem from an empty list because there
                        // are no files, and the user needs to be told which.
                        for (dir, err) in &scan.unreadable {
                            self.show_toast(
                                format!("Cannot read {}: {err}", dir.display()),
                                ToastKind::Error,
                            );
                        }
                        self.sf2_ui.sf2_file_list = scan.files;
                    }
                    // Show where files are actually picked up from. On Android
                    // this is the app's own storage: /sdcard/Download is
                    // scanned too but is normally unreadable without storage
                    // permissions this app does not request.
                    #[cfg(target_os = "android")]
                    ui.label(
                        egui::RichText::new(format!("Put .sf2 in {}", sf2_dir().display()))
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
                    if ui.button("Open folder").clicked() {
                        let dir = sf2_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        #[cfg(not(target_os = "android"))]
                        {
                            let _ = std::process::Command::new("xdg-open").arg(&dir).spawn();
                        }
                    }
                });

                if !self.sf2_ui.sf2_drums_loaded_name.is_empty() {
                    ui.horizontal(|ui| {
                        let mut drums = self.sf2_ui.sf2_drums_enabled;
                        if ui.checkbox(&mut drums, "SF2 Drums").changed() {
                            self.sf2_ui.sf2_drums_enabled = drums;
                            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetDrumsSf2Mode { enabled: drums });
                            self.core_state_ui.config.sf2.drums_sf2 = drums;
                            self.mark_config_dirty();
                        }
                    });
                }

                if ui.checkbox(&mut self.core_state_ui.config.ui.led_companion, "LED companion (bank-2 pads)").changed() {
                    self.mark_config_dirty();
                }

                if ui.checkbox(&mut self.core_state_ui.config.ui.show_telemetry, "Show telemetry (drops/errs, JACK, dsp load)").changed() {
                    self.mark_config_dirty();
                }

                if self.sf2_ui.sf2_keys_soundfont.is_some() || self.sf2_ui.sf2_drums_soundfont.is_some() {
                    ui.horizontal(|ui| {
                        ui.label("Block size:");
                        let mut bs = self.sf2_ui.sf2_block_size;
                        let old = bs;
                        egui::ComboBox::from_id_salt("sf2_block")
                            .selected_text(format!("{bs} samples"))
                            .show_ui(ui, |ui| {
                                for &s in &[8, 16, 32, 64] {
                                    let ms = s as f32 / self.core_state_ui.sample_rate as f32 * 1000.0;
                                    ui.selectable_value(&mut bs, s, format!("{s} ({ms:.2}ms)"));
                                }
                            });
                        if bs != old {
                            self.sf2_ui.sf2_block_size = bs;
                            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetSf2BlockSize { size: bs });
                            self.core_state_ui.config.sf2.block_size = bs;
                            self.mark_config_dirty();
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Sample offset:");
                        let old = self.sf2_ui.sf2_sample_offset_ms;
                        ui.add(egui::Slider::new(&mut self.sf2_ui.sf2_sample_offset_ms, 0.0..=50.0)
                            .suffix(" ms")
                            .fixed_decimals(1));
                        if self.sf2_ui.sf2_sample_offset_ms != old {
                            let _ = self.core_state_ui.ctrl_tx.push(ControlEvent::SetSf2SampleOffset { ms: self.sf2_ui.sf2_sample_offset_ms });
                            self.core_state_ui.config.sf2.sample_offset_ms = self.sf2_ui.sf2_sample_offset_ms;
                            self.core_state_ui.global_dirty = true;
                        }
                    });
                }

                ui.colored_label(
                    theme::TEXT_SECONDARY,
                    format!("Place .sf2 files in: {}", sf2_dir().display()),
                );

            });
        self.settings_audio_ui.show_settings = open;
    }

    /// Diff по двум dropdown'ам (клавиатура/футсвич): новые выбранные —
    /// connect, убранные — drop (замыкание удаляет коннект из слот-карты
    /// lib.rs). Итог пишется в config.midi.port_names (клавиатура = слот 0,
    /// футсвич = слот 1) и зеркалится в midi_connected_ports. Дубль одного
    /// порта в обоих dropdown'ах коннектится один раз.
    pub(super) fn apply_midi_changes(&mut self) {
        let kb = self.settings_audio_ui.selected_midi_port.clone();
        let fs = self.settings_audio_ui.selected_footswitch_port.clone();
        let mut selected: Vec<String> = Vec::new();
        if let Some(p) = kb { selected.push(p); }
        if let Some(p) = fs { if !selected.contains(&p) { selected.push(p); } }
        let mut connected = self.settings_audio_ui.midi_connected_ports.clone();

        // Убранные порты: закрыть их коннекты.
        let removed: Vec<String> = connected.iter().filter(|c| !selected.contains(c)).cloned().collect();
        for name in &removed {
            if let Some(drop_port) = &self.core_state_ui.on_midi_drop_port {
                drop_port(name);
            }
        }
        connected.retain(|c| selected.contains(c));

        // Новые порты: connect.
        for name in &selected {
            if connected.contains(name) { continue; }
            if let Some(reconnect) = &mut self.core_state_ui.on_midi_reconnect {
                match reconnect(name) {
                    Ok(()) => {
                        connected.push(name.clone());
                        self.show_toast(format!("MIDI: {name}"), ToastKind::Success);
                    }
                    Err(e) => { self.show_toast(format!("MIDI error: {e}"), ToastKind::Error); }
                }
            }
        }

        self.settings_audio_ui.midi_connected_ports = connected;
        self.core_state_ui.config.midi.port_names = selected;
        self.snapshot_preset_and_mark_dirty();
    }

    /// MIDI hotplug: порт пропал из системы (BT-разрыв) — коннект midir
    /// мёртв, закрыть его слот; ВЫБРАННЫЙ юзером порт вернулся — реконнект
    /// по имени (без хардкода: список выбранных живёт в
    /// config.midi.port_names). Вызывается при announce-событиях ядра + фолбэк раз в 10 с из update.
    pub(super) fn midi_hotplug_check(&mut self) {
        let Ok(ports) = midi::list_ports() else { return };
        let connected = self.settings_audio_ui.midi_connected_ports.clone();
        let gone: Vec<String> = connected.iter().filter(|c| !ports.contains(*c)).cloned().collect();
        for name in &gone {
            if let Some(drop_port) = &self.core_state_ui.on_midi_drop_port {
                drop_port(name);
            }
        }
        self.settings_audio_ui.midi_connected_ports.retain(|c| ports.contains(c));
        let selected = self.core_state_ui.config.midi.port_names.clone();
        for name in selected {
            if !ports.contains(&name) { continue; }
            if self.settings_audio_ui.midi_connected_ports.contains(&name) { continue; }
            if let Some(reconnect) = &mut self.core_state_ui.on_midi_reconnect {
                if reconnect(&name).is_ok() {
                    self.settings_audio_ui.midi_connected_ports.push(name.clone());
                    self.show_toast(format!("MIDI: {name}"), ToastKind::Success);
                }
            }
        }
    }
}

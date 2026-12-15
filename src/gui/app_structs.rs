//! App substructs: god-struct App разбит на подсистемы (techdebt S4-gui
//! residue). Behavior-preserving move — поля verbatim из `App` (тип, vis,
//! doc- и cfg-атрибуты сохранены 1:1).

use super::*;

/// LED console / companion-process state.
pub struct LedUi {
    // Bank-2 pad console
    pub console: led_console::LedConsole,
    pub console_rx: Option<std::sync::mpsc::Receiver<(u8, bool)>>,
    pub flash: note_flash::NoteFlashState,
    pub flash_rx: rtrb::Consumer<crate::midi::NoteFlash>,
    pub led_snapshot: [[u8; 3]; 16],
    pub led_dirty: bool,
    pub led_socket: Option<std::sync::mpsc::Sender<String>>,
    pub led_socket_alive: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    pub led_socket_failed_at: Option<std::time::Instant>,
    /// In-flight connect attempt (runs off the GUI thread — unix connect
    /// blocks on a full peer backlog).
    pub led_connecting:
        Option<std::sync::mpsc::Receiver<std::io::Result<std::os::unix::net::UnixStream>>>,
    pub led_last_send: Option<std::time::Instant>,
    /// Companion process WE spawned (never kill a foreign one).
    pub led_child: Option<std::process::Child>,
    /// Backoff gate for (re)spawn attempts (crash / spawn failure).
    pub led_spawn_backoff: Option<std::time::Instant>,
    /// Last seen console mode — mode-entry window sync (#50 finding 4).
    pub console_prev_mode: Option<led_console::Mode>,
    // Navigate button timing
    pub nav_press_time: Option<std::time::Instant>,
    pub mute_window: usize,   // first part idx visible on MUTE slots 1..=7
}

/// Audio device disconnect detection + reconnect, shared handles.
pub struct AudioReconnectUi {
    pub audio_disconnected: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Device name the current stream was built on (TECHDEBT #18). `None` =
    /// unknown (device.name() failed) — name poll disabled, dead-stream flag
    /// still works.
    pub audio_device_name: Option<String>,
    /// Host the current stream was built on (PR #9). The default-device name
    /// poll only makes sense when the stream itself lives on the default
    /// host; cross-host names never match and cause false reconnects.
    pub audio_host_id: cpal::HostId,
    /// Hotplug reconnect retry state machine (TECHDEBT #18).
    pub audio_watch: crate::audio::ReconnectPolicy,
    pub _audio_handle: Option<crate::audio::AudioBackend>,
    pub midi_tx_shared: crate::midi::SharedMidiTx,
    /// Heap objects the engine and the audio callback handed back. Dropping
    /// them here is what keeps free() off the audio thread.
    pub engine_trash_rx: crate::trash::TrashRx,
    pub cb_trash_rx: crate::trash::TrashRx,
}

/// Pitch step sequencer.
pub struct PitchSeqUi {
    pub pitch_seq_step_atoms: Vec<std::sync::Arc<std::sync::atomic::AtomicU8>>,
    pub pitch_seq_enabled: [bool; 2],
    pub pitch_seq_steps: [[crate::synth::step_seq::PitchStep; 16]; 2],
    pub pitch_seq_length: [u8; 2],
    pub pitch_seq_rate: [u8; 2],
    pub pitch_seq_scale: [u8; 2],
    pub pitch_seq_swing: [f32; 2],
}

/// SF2 sampler.
pub struct Sf2Ui {
    /// One-shot SF2 parse worker (techdebt GUI I/O): receiver of the in-flight
    /// load. None = idle. Polled unconditionally in update() — the settings
    /// panel may be closed while a load runs.
    pub sf2_worker_rx: Option<sf2::Sf2WorkerRx>,
    /// True while an SF2 parse is on a worker thread: shared keys/drums guard
    /// (a second spawn would overwrite the receiver and lose the result).
    pub sf2_loading: bool,
    /// Startup only: drums SF2 index queued behind the in-flight keys load
    /// (the shared guard would silently drop a direct second call); drained
    /// by the SF2 worker poll after the keys result applies.
    pub sf2_pending_drums: Option<usize>,
    /// SF2 release-time scale (1.0 = file defaults)
    pub sf2_release_scale: f32,
    pub sf2_file_list: Vec<(String, std::path::PathBuf)>,
    pub sf2_keys_selected: Option<usize>,
    pub sf2_keys_loaded_name: String,
    pub sf2_drums_selected: Option<usize>,
    pub sf2_drums_loaded_name: String,
    pub sf2_drums_enabled: bool,
    pub sf2_keys_soundfont: Option<std::sync::Arc<rustysynth::SoundFont>>,
    pub sf2_drums_soundfont: Option<std::sync::Arc<rustysynth::SoundFont>>,
    pub sf2_block_size: usize,
    pub sf2_sample_offset_ms: f32,
}

/// Instrument browser / patch search.
pub struct BrowserUi {
    // Patch search
    pub preset_search: String,
    /// Some(part) = instrument browser modal is open for this part
    pub inst_browser_part: Option<usize>,
    /// Keyboard nav (VS Code Quick Pick): highlighted row in the browser flat list
    pub inst_browser_index: usize,
    /// Курсор ещё не посажен на текущий инструмент парта (при открытии браузера)
    pub inst_browser_seeded: bool,
    /// Search text at last index reset — detects filter changes
    pub inst_browser_last_search: String,
    /// (#37) центрировать выделенную строку один раз (стрелки / открытие / сброс фильтра);
    /// колесо мыши НЕ ставит флаг — список не прыгает при ручном скролле
    pub inst_browser_scroll: bool,
}

/// Performance save/load, pad-perf map, track folders manager, console perf
/// lists.
pub struct PerfUi {
    pub perf_window: usize,   // first perf_list idx visible on slots 1..=7
    /// First folder idx visible on Tracks-mode slots 1..=7 (#57).
    pub tracks_window: usize,
    /// Keyboard-selected folder in the Tracks manager (#35); None = nothing
    /// selected yet (Enter is a no-op until arrows moved once).
    pub tracks_sel: Option<usize>,
    /// Last-frame focus of the rename TextEdit in the Tracks manager —
    /// conservative nav guard (set during draw, read next frame in update()).
    pub tracks_rename_focus: bool,
    /// Track Folders: armed delete confirmation (auto-disarm) — #57 UX.
    pub tracks_del_armed: Option<std::time::Instant>,
    // Performance save/load
    pub perf_name: String,
    pub perf_list: Vec<(String, std::path::PathBuf)>,
    /// Консольный список перфов (#57): активная папка (алиасы, tombstone =
    /// None-path) или плоский perf_list. Все консольные сайты читают кэш.
    pub console_list: Vec<(String, Option<std::path::PathBuf>)>,
    /// Алиасы активной папки (FolderPerfs). HOME-синий ряд = console_list
    /// (ВСЕГДА полный список перфов, независимо от трека — юзер 2026-11-08);
    /// папка-фильтрация живёт ТОЛЬКО в этом списке.
    pub folder_console_list: Vec<(String, Option<std::path::PathBuf>)>,
    // Pad performance map: 16 pads (notes 36-51) → performance names
    pub show_pad_perf: bool,
    /// Track folders manager modal (#57).
    pub show_tracks_manager: bool,
    pub pad_perf_map: [Option<String>; 16],
    pub pad_prev_state: [u8; 16],
}

/// MIDI file sequencer.
pub struct MidiSeqUi {
    // MIDI file sequencer
    /// One-shot MIDI parse worker (techdebt GUI I/O): fs::read + parse_midi
    /// off the GUI thread. None = idle. Polled unconditionally in update().
    pub midi_worker_rx: Option<midi_seq::MidiWorkerRx>,
    /// True while a MIDI parse is on a worker thread: re-enter guard for
    /// Load button / file pick.
    pub midi_loading: bool,
    pub show_midi_seq: bool,
    pub midi_seq_path: String,
    pub midi_seq_tracks: Vec<midi_seq::MidiSeqTrackGui>,
    pub midi_seq_playing: bool,
    pub midi_seq_looping: bool,
    pub midi_seq_bpm: Option<f32>,
    pub midi_seq_play_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    pub midi_seq_pos_atom: std::sync::Arc<std::sync::atomic::AtomicU32>,
    /// Result of an async file picker (zenity/kdialog subprocess). None = no pending pick.
    pub midi_seq_file_pick: Option<std::sync::Arc<std::sync::Mutex<Option<String>>>>,
}

/// Transport-level state: per-part undo/redo snapshots, SEQ routing atom.
pub struct TransportUi {
    // Undo/redo (#31): UNIFIED per-part snapshots — patch parameter editing
    // AND live part actions (mute/pan/transpose/patch click) in one stack.
    pub undo_stack: std::collections::VecDeque<PartUndoSnapshot>,
    pub redo_stack: Vec<PartUndoSnapshot>,
    /// 0 = SEQ buttons → drums, 1 = SEQ buttons → looper
    pub seq_target_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// Transpose of the ACTIVE part (semitones), last seen via
    /// ParamFeedback::PartTranspose — octave badge in the top bar. Resynced
    /// from the GUI mirror on part switch (see set_active_part).
    pub octave_display: i8,
    /// While Some and in the future, the badge renders strong/warn (600 ms
    /// flash after a transpose change).
    pub octave_flash_until: Option<std::time::Instant>,
}

/// Audio/MIDI device settings dialog state.
pub struct SettingsAudioUi {
    pub current_host: String,
    #[cfg(not(target_os = "android"))]
    pub available_hosts: Vec<(cpal::HostId, &'static str)>,
    #[cfg(not(target_os = "android"))]
    pub supported_sample_rates: Vec<u32>,

    pub midi_port_names: Vec<String>,
    /// Мультипорт: имена портов, чей коннект сейчас жив.
    pub midi_connected_ports: Vec<String>,
    /// MIDI hotplug: время последнего rescan (фолбэк announce-нити, 10 с).
    pub midi_poll_last: Option<std::time::Instant>,
    /// MIDI hotplug: announce-нить (alsa) пулит сюда при событиях ядра.
    pub midi_hotplug_rx: Option<std::sync::mpsc::Receiver<()>>,

    pub show_settings: bool,
    #[cfg(not(target_os = "android"))]
    pub selected_host_idx: usize,
    pub selected_sample_rate: u32,
    pub selected_buffer_size: u32,
    /// Клавиатура (dropdown «MIDI In») → config.midi.port_names[0].
    pub selected_midi_port: Option<String>,
    /// Футсвич (dropdown «Footswitch MIDI In») → port_names[1].
    pub selected_footswitch_port: Option<String>,
    pub is_jack: bool,
}

/// Drum sequencer GUI state: patterns, kit save/load, pads/remap, chain.
pub struct DrumSeqUi {
    // Drum sequencer GUI state
    pub show_drums: bool,
    pub drum_patterns: [DrumPattern; 8],
    pub drum_params: [DrumSlotParams; NUM_DRUM_SLOTS],
    /// GUI-зеркало mute слотов (источник истины — GUI, как drum_params).
    pub drum_slot_mutes_view: [bool; NUM_DRUM_SLOTS],
    /// Drum note remap table: slot i plays mapped note drum_remap[i].
    pub drum_remap: [u8; 16],
    pub drum_pad_vel: [u8; 16],
    /// Sound names per kit note (index = note - 30, range 30..=55); from the
    /// loaded SF2 kit (fallback: GM names for 36..=51, empty elsewhere)
    pub drum_kit_names: [String; 26],
    pub show_drum_remap: bool,
    /// Remap dialog for a single hardware pad (0..16), from drawn-pad click
    pub remap_pad: Option<usize>,
    pub drum_volume: f32,
    pub drum_fixed_velocity: bool,
    pub drum_bpm: f32,
    pub drum_swing: f32,
    pub drum_playing: bool,
    pub drum_recording: bool,
    pub drum_current_pattern: u8,
    pub drum_step_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    pub drum_play_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    pub drum_rec_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// Live pattern from the engine (#32 Phase 5): the ONLY source of truth
    /// for drum_current_pattern — the grid, console view and LED would lie
    /// after a chain switch otherwise.
    pub drum_pattern_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// Chain mode (GUI toggle; the engine holds the authoritative mask).
    pub drum_chain_on: bool,
    /// GUI mirror of the chain mask for marking the selector (lossy under
    /// ring overflow like every GUI→engine push).
    pub drum_chain_mask: u8,
    pub drum_metronome: bool,
    /// Previous sequencer step (downbeat-flash edge detection)
    pub drum_prev_step: u8,
    /// Instant of the last beat-1 transition (GUI flash)
    pub drum_beat_flash: Option<std::time::Instant>,
    pub pat_window: usize,    // first pattern idx visible on slots 1..=7
    /// Pattern whose LED-window move waits for the engine's confirmed atom
    /// (audit rhythm #20): a dropped DrumSeqPattern push would otherwise leave
    /// the window pointing at a pattern that never became active. Set by the
    /// optimistic console actions, fired+cleared by the atom resync below.
    pub pending_window_pattern: Option<u8>,
    pub drum_undo_atom: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub drum_redo_atom: std::sync::Arc<std::sync::atomic::AtomicBool>,
    pub drum_clear_confirm: Option<std::time::Instant>,
    /// Two-stage confirm for Pad Remap «Reset» (remap 1:1 + zero velocities)
    pub pad_remap_reset_confirm: Option<std::time::Instant>,
    // Drum kit save/load
    pub drum_kit_name: String,
    pub drum_kit_list: Vec<(String, std::path::PathBuf)>,
    pub drum_midi_import_path: String,
}

/// Live looper: capture/layers, mutes, master-capture atoms.
pub struct LooperUi {
    // Looper
    pub show_looper: bool,
    pub looper_atoms: std::sync::Arc<LooperAtoms>,
    pub looper_display: std::sync::Arc<std::sync::Mutex<LooperDisplay>>,
    pub looper_bars: u8,
    pub looper_quantize: u8,
    pub looper_clear_confirm: Option<std::time::Instant>,
    pub looper_layer_mute: [bool; 256],
    pub looper_solo_layer: Option<u8>,
    /// Looper record source: true = Mix (all sounding parts, default),
    /// false = active part only. Live transport state — not persisted
    /// (like seq_target); re-pushed on audio reconnect.
    pub looper_source_mix: bool,
    /// Per-part looper replay mute (TECHDEBT #30/#34), indexed by part.
    /// Not persisted; re-pushed on audio reconnect (same as layer mutes).
    pub looper_part_mutes: [bool; 16],
    /// Master capture state: 0 idle, 1 armed, 2 capturing, 3 closing —
    /// looper state label shows "ARMED" / "REC k/N"
    pub master_rec_state: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// Current capture cycle (1-based)
    pub master_rec_cycle: std::sync::Arc<std::sync::atomic::AtomicU8>,
}

/// Core engine/config state shared by all subsystems.
pub struct CoreStateUi {
    pub patches: Vec<Patch>,
    pub note_state: NoteState,
    pub pad_state: midi::PadState,
    pub ctrl_tx: crate::metrics::CountingProducer<ControlEvent>,
    pub sample_rate: u32,

    pub config: Config,

    /// Layer states
    pub parts: Vec<PartState>,
    /// Currently edited part (0 = A, 1 = B)
    pub active_part: usize,

    pub on_midi_reconnect: Option<super::MidiReconnectFn>,
    /// Убирает порт из слот-карты lib.rs (drop закрывает коннект).
    pub on_midi_drop_port: Option<super::MidiDropPortFn>,

    /// Collapsed patch categories
    pub collapsed_categories: HashSet<String>,

    /// Feedback from audio thread
    pub feedback_rx: Option<rtrb::Consumer<ParamFeedback>>,
    /// CC mapping
    pub cc_map: CcMap,
    /// MIDI Learn target parameter key
    pub midi_learn_target: Option<&'static str>,
    /// Program change atom for patch feedback
    pub _program_change_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    /// Sustain pedal state (CC64) from engine — pedal/fader/GUI toggle
    pub sustain_atom: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Static pedal-up release duration (None = off, patch release)
    pub sustain_release: Option<f32>,
    /// Global params display values (effects, volume, lfo rate)
    pub global_params: std::collections::BTreeMap<String, f32>,
    /// Pickup indicators: param_key → knob position (for showing direction arrow)
    pub pickup_indicators: std::collections::BTreeMap<String, f32>,
    pub active_part_atom: std::sync::Arc<std::sync::atomic::AtomicU8>,
    // Keybindings
    pub keybinds: keybinds::Keybinds,
    pub show_keybinds_window: bool,
    pub keybind_capturing: Option<keybinds::KeyAction>,
    pub keybinds_reset_confirm: Option<std::time::Instant>,
    pub unbind_confirm: Option<(keybinds::KeyAction, std::time::Instant)>,
    pub last_config_save: std::time::Instant,
    /// (F3) конфиг изменился в памяти и ждёт записи на диск (flush_config).
    pub config_dirty: bool,
    /// Smoothed DSP load percentage shown in the header.
    pub dsp_load: f32,
    /// Decaying peak-hold of DSP load, shown next to `dsp_load`.
    pub dsp_peak: f32,
    pub global_dirty: bool,
    /// (#39/#44) «Что сейчас крутят»: имя шкалы + отформатированное значение +
    /// момент последнего тика — индикатор в правом углу топ-бара, авто-скрытие
    /// через 2 с после последнего изменения (fade 300 мс; практика OSD HUD).
    pub active_knob: Option<(String, String, std::time::Instant)>,
    // Toast notifications
    pub toasts: Vec<Toast>,
    // Oscilloscope
    pub scope_buf: std::sync::Arc<crate::synth::ScopeBuffer>,
    /// Последний виденный write-индекс scope_buf: не изменился = тишина
    /// (аудио-гейт не пушит) — рисование осциллографа пропускается.
    pub last_scope_write: usize,
    // Split mode
    pub split_point: u8,   // MIDI note where right zone starts (default 60 = C4)
    // FX Chain panel
    pub show_fx_chain: bool,
}

/// Misc residue: dialogs, drag state, confirms not tied to a subsystem.
pub struct MiscUi {
    /// Part pending removal (middle-click on tab, confirmation dialog)
    pub pending_remove_part: Option<usize>,
    /// Show help dialog
    pub show_help: bool,
    /// Drag-and-drop part swap (#54): исходный слот драга за хендл ⠿,
    /// живёт в пределах GUI-фрейма/драга (Some пока pointer down).
    pub part_drag_src: Option<usize>,
    /// #54: цель драга (строка под pointer во время драга) — commit на
    /// drag_stopped хендла
    pub part_drag_dst: Option<usize>,
    pub fx_reset_confirm: Option<std::time::Instant>,
}

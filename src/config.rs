//! Persistent settings: audio backend, buffer size, sample rate, MIDI port.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[cfg(target_os = "android")]
static ANDROID_DATA_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
pub fn set_android_data_dir(path: std::path::PathBuf) {
    let _ = ANDROID_DATA_DIR.set(path);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub audio: AudioSettings,
    pub midi: MidiSettings,
    pub ui: UiSettings,
    #[serde(default)]
    pub cc_map: Option<crate::cc_map::CcMapRaw>,
    #[serde(default)]
    pub sf2: Sf2Settings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sf2Settings {
    /// Path to the loaded SF2 file (legacy, used as fallback for keys_file_path).
    #[serde(default)]
    pub file_path: Option<String>,
    /// Path to the SF2 file for keys (parts A/B).
    #[serde(default)]
    pub keys_file_path: Option<String>,
    /// Path to the SF2 file for drums.
    #[serde(default)]
    pub drums_file_path: Option<String>,
    /// Layer A uses SF2 mode.
    #[serde(default)]
    pub layer_a_sf2: bool,
    /// GM program number for part A.
    #[serde(default)]
    pub layer_a_program: u8,
    /// Layer B uses SF2 mode.
    #[serde(default)]
    pub layer_b_sf2: bool,
    /// GM program number for part B.
    #[serde(default)]
    pub layer_b_program: u8,
    /// Drums use SF2 mode.
    #[serde(default)]
    pub drums_sf2: bool,
    /// Pad-note remap tables per drums kit (key = kit file name or "internal"), len 16.
    #[serde(default)]
    pub drums_remaps: std::collections::HashMap<String, Vec<u8>>,
    /// Per-pad velocity overrides per drums kit (key = kit file name or
    /// "internal"), len 16, 0 = off.
    #[serde(default)]
    pub drums_vels: std::collections::HashMap<String, Vec<u8>>,
    /// SF2 internal block size (samples). Higher = less CPU, more latency.
    #[serde(default = "default_sf2_block_size")]
    pub block_size: usize,
    /// SF2 sample start offset in ms — skip initial attack to reduce perceived latency.
    #[serde(default)]
    pub sample_offset_ms: f32,
}

fn default_sf2_block_size() -> usize { 8 }

impl Default for Sf2Settings {
    /// derive(Default) давал block_size: 0 (serde-default = 8) — свежий
    /// конфиг нёс 0 до клэмпа в sampler (audit data #F8).
    fn default() -> Self {
        Self {
            file_path: None,
            keys_file_path: None,
            drums_file_path: None,
            layer_a_sf2: false,
            layer_a_program: 0,
            layer_b_sf2: false,
            layer_b_program: 0,
            drums_sf2: false,
            drums_remaps: Default::default(),
            drums_vels: Default::default(),
            block_size: default_sf2_block_size(),
            sample_offset_ms: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioSettings {
    pub backend: String,
    pub sample_rate: u32,
    pub buffer_size: u32,
    /// DSP-bus fine trim in dB (parts + internal drums; not SF2). 0.0 = unity.
    /// Matching is carried by the measured SF2_CAL_GAIN, so both defaults are 0.
    #[serde(default)]
    pub dsp_trim_db: f32,
    /// SF2 fine trim in dB on top of the measured SF2_CAL_GAIN.
    #[serde(default)]
    pub sf2_trim_db: f32,
}

#[derive(Debug, Clone, Serialize)]
pub struct MidiSettings {
    /// Выбранные MIDI-входы (мультипорт: клавиатура + футсвич).
    /// Миграция из старого port_name: Option<String> — None→[], Some(n)→[n]
    /// (ручной Deserialize ниже: derive не видит старое поле, если новое
    /// отсутствует).
    #[serde(default)]
    pub port_names: Vec<String>,
}

impl<'de> Deserialize<'de> for MidiSettings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default)]
            port_names: Option<Vec<String>>,
            #[serde(default)]
            port_name: Option<String>,
        }
        let raw = Raw::deserialize(d)?;
        let port_names = raw.port_names.unwrap_or_else(|| {
            // Старый конфиг: одиночный порт → одноэлементный Vec.
            raw.port_name.map(|n| vec![n]).unwrap_or_default()
        });
        Ok(MidiSettings { port_names })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct PartUiState {
    #[serde(default)]
    pub mute: bool,
    /// Note mode: 0=Poly, 1=Bass (the old root_only), 2=Root (chord root).
    #[serde(default)]
    pub note_mode: u8,
    /// Legacy flag (pre-note_mode configs). Never written anymore
    /// (skip_serializing); kept so old files parse and can be mapped:
    /// root_only=true + no explicit mode → Bass (see migrate_legacy_root_only).
    #[serde(default, skip_serializing)]
    pub root_only: bool,
    /// Sustain pedal affects this part — default true (behaviour as before).
    #[serde(default = "default_true")]
    pub sustain_enabled: bool,
    /// Part ignores Pitch Bend (TECHDEBT #55).
    #[serde(default)]
    pub ignore_pb: bool,
    /// Part ignores Mod Wheel (TECHDEBT #55).
    #[serde(default)]
    pub ignore_mw: bool,
}

impl PartUiState {
    /// Read-side legacy migration: root_only=true with no explicit note_mode
    /// means the old bass split → NOTE_MODE_BASS. No-op otherwise.
    pub fn migrate_legacy_root_only(&mut self) {
        if self.root_only && self.note_mode == crate::synth::NOTE_MODE_POLY {
            self.note_mode = crate::synth::NOTE_MODE_BASS;
        }
    }
}

fn default_true() -> bool { true }

/// Папка-трек (#57): упорядоченный список АЛИАСОВ перфов (по имени).
/// Правка перфа-оригинала живёт во всех папках; отсутствующий перф =
/// tombstone-слот (тёмный пэд, warn-on-press).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerfFolder {
    pub name: String,
    #[serde(default)]
    pub perfs: Vec<String>,
}

/// Резолв папки (#57): алиасы → (name, Option<path>). Отсутствующий перф
/// ОСТАЁТСЯ tombstone-слотом (None) — раскладка пэдов стабильна, пэд тёмный,
/// нажатие = warn (research-канон setlists: warn-on-press). None = плоский
/// список (fallback до создания папок).
pub fn resolve_folder_entries(
    perf_list: &[(String, std::path::PathBuf)],
    folder: Option<&PerfFolder>,
) -> Vec<(String, Option<std::path::PathBuf>)> {
    match folder {
        Some(f) => f.perfs.iter()
            .map(|name| {
                let path = perf_list.iter().find(|(n, _)| n == name).map(|(_, p)| p.clone());
                (name.clone(), path)
            })
            .collect(),
        None => perf_list.iter()
            .map(|(n, p)| (n.clone(), Some(p.clone())))
            .collect(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiSettings {
    pub window_width: f32,
    pub window_height: f32,
    #[serde(default)]
    pub maximized: bool,
    pub last_preset: Option<String>,
    #[serde(default)]
    pub collapsed_categories: Vec<String>,
    #[serde(default = "default_master_volume")]
    pub master_volume: f32,
    #[serde(default = "default_master_tone")]
    pub master_tone: f32,
    #[serde(default = "default_fader_reverb")]
    pub fader_reverb: f32,
    #[serde(default = "default_fader_delay")]
    pub fader_delay: f32,
    #[serde(default = "default_pitch_bend_range")]
    pub pitch_bend_range: u8,
    #[serde(default = "default_drum_volume")]
    pub drum_volume: f32,
    /// Drum velocity off: all hits at 127 (for velocity-less controllers)
    #[serde(default)]
    pub drum_fixed_velocity: bool,
    /// Metronome click synced to the drum step sequencer.
    #[serde(default)]
    pub drum_metronome: bool,
    /// Static pedal-up release in seconds (None = off, patch release)
    #[serde(default)]
    pub sustain_release: Option<f32>,
    /// SF2 release-time scale, 1.0 = file defaults (GM2 CC72 semantics)
    #[serde(default = "default_sf2_release_scale")]
    pub sf2_release_scale: f32,
    #[serde(default = "default_layer_a_volume")]
    pub layer_a_volume: f32,
    #[serde(default = "default_layer_b_volume")]
    pub layer_b_volume: f32,
    /// Pad performance map: 16 slots (notes 36-51) → performance name.
    #[serde(default)]
    pub pad_perf_map: Vec<Option<String>>,
    /// Папки-треки (setlists): алиасы перфов по имени (#57).
    #[serde(default)]
    pub perf_folders: Vec<PerfFolder>,
    /// Активная папка консоли (None = плоский список всех перфов).
    #[serde(default)]
    pub active_folder: Option<usize>,
    /// Keyboard split note persisted across restarts.
    #[serde(default)]
    pub split_point: Option<u8>,
    /// Last loaded performance — restored at startup.
    #[serde(default)]
    pub last_performance: Option<String>,
    /// Live per-part toggles that must survive restarts (mute / root-only).
    #[serde(default)]
    pub parts_state: Vec<PartUiState>,
    /// Bank-2 LED console companion (unix socket). Off = never connect.
    #[serde(default)]
    pub led_companion: bool,
    /// Companion spawn command path (python3 hardcoded); `~/` expands to HOME.
    #[serde(default = "default_led_companion_cmd")]
    pub led_companion_cmd: String,
    /// Keybindings: egui key name → action string. `None` = key absent from
    /// config (use defaults); `Some(map)` — even empty — is the user's
    /// explicit bind set (empty = user unbound everything).
    #[serde(default)]
    pub keybinds: Option<std::collections::HashMap<String, String>>,
    /// (#44) Top-bar telemetry (host/SR/buf/dsp load, drops/errs). Hidden by default.
    #[serde(default)]
    pub show_telemetry: bool,
    /// (#30) Drum sequencer + looper unit docked to the window bottom (true,
    /// as before) or drawn as a whole on the Drums tab (false).
    #[serde(default = "default_true")]
    pub dock_bottom_unit: bool,
    /// (#34) Last top-left corner of the Instrument Browser window; None =
    /// egui default. Written every frame while the window is open.
    #[serde(default)]
    pub inst_browser_pos: Option<[f32; 2]>,
    /// Пользовательский ресайз высоты Instrument Browser; None = дефолт
    /// (доля монитора, theme::BROWSER_WIN_H_FRAC). Пишется каждый кадр, пока
    /// окно открыто — переживает перезапуск.
    #[serde(default)]
    pub inst_browser_size: Option<[f32; 2]>,
    /// Действия кнопок футсвича (CC 80-83), имена из FOOTSWITCH_ACTIONS.
    /// Vec + normalize-on-load (не [String; 4]: кривой JSON длины ≠ 4 валит
    /// весь конфиг — review M3).
    #[serde(default = "default_footswitch_actions")]
    pub footswitch_actions: Vec<String>,
}

/// Каталог действий футсвича (Settings UI). Индекс в массиве = RT-id
/// (synth::FS_REC и т.д.) — порядок менять НЕЛЬЗЯ.
pub const FOOTSWITCH_ACTIONS: [&str; 6] =
    ["Rec", "Tap Tempo", "Oct Down", "Oct Up", "Mute", "Off"];

fn default_footswitch_actions() -> Vec<String> {
    ["Rec", "Tap Tempo", "Oct Down", "Oct Up"].iter().map(|s| s.to_string()).collect()
}

/// Нормализация до ровно 4 элементов: пэд «Off», лишнее срезается,
/// неизвестные имена → «Off» (hand-edited config).
pub fn normalize_footswitch_actions(v: &mut Vec<String>) {
    v.truncate(4);
    while v.len() < 4 { v.push("Off".to_string()); }
    for a in v.iter_mut() {
        if !FOOTSWITCH_ACTIONS.contains(&a.as_str()) { *a = "Off".to_string(); }
    }
}

/// String → RT-id для SetFootswitchActions (config на GUI-потоке — ок).
pub fn footswitch_action_ids(ui: &UiSettings) -> [u8; 4] {
    let mut acts = ui.footswitch_actions.clone();
    normalize_footswitch_actions(&mut acts);
    let mut out = [crate::synth::FS_NOOP; 4];
    for (i, a) in acts.iter().enumerate() {
        out[i] = FOOTSWITCH_ACTIONS.iter().position(|&c| c == a)
            .map(|p| p as u8)
            .unwrap_or(crate::synth::FS_NOOP);
    }
    out
}

fn default_led_companion_cmd() -> String { "~/Projects/smk37_config/pad_console.py".to_string() }

/// Expand a leading `~/` to the user home directory; everything else verbatim.
pub fn expand_home(p: &str) -> std::path::PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    std::path::PathBuf::from(p)
}

fn default_sf2_release_scale() -> f32 { 1.0 }

fn default_master_volume() -> f32 { 0.8 }
fn default_master_tone() -> f32 { 20000.0 }
fn default_fader_reverb() -> f32 { 0.0 }
fn default_fader_delay() -> f32 { 0.0 }
fn default_pitch_bend_range() -> u8 { 2 }
fn default_drum_volume() -> f32 { 0.8 }
fn default_layer_a_volume() -> f32 { 0.8 }
fn default_layer_b_volume() -> f32 { 0.5 }

impl Default for Config {
    fn default() -> Self {
        Self {
            audio: AudioSettings {
                backend: "JACK".to_string(),
                sample_rate: 48000,
                buffer_size: 256,
                // 0.0 = engines already matched via the measured SF2_CAL_GAIN
                // (DSP/SF2 RMS ratio 11.71 = 21.4 dB, FluidR3_GM piano C4 vs
                // DSP Init C4, 2026-11-01). Old configs without these fields
                // get the same defaults via serde → also matched.
                dsp_trim_db: 0.0,
                sf2_trim_db: 0.0,
            },
            midi: MidiSettings { port_names: Vec::new() },
            cc_map: None,
            sf2: Sf2Settings::default(),
            ui: UiSettings {
                window_width: 720.0,
                window_height: 400.0,
                maximized: false,
                last_preset: None,
                collapsed_categories: Vec::new(),
                master_volume: 0.8,
                master_tone: 20000.0,
                fader_reverb: 0.0,
                fader_delay: 0.0,
                pitch_bend_range: 2,
                drum_volume: 0.8,
                drum_fixed_velocity: false,
                drum_metronome: false,
                sustain_release: None,
                sf2_release_scale: 1.0,
                layer_a_volume: 0.8,
                layer_b_volume: 0.5,
                pad_perf_map: Vec::new(),
                perf_folders: Vec::new(),
                active_folder: None,
                split_point: None,
                last_performance: None,
                led_companion: false,
                led_companion_cmd: default_led_companion_cmd(),
            parts_state: Vec::new(),
                keybinds: None,
                show_telemetry: false,
                dock_bottom_unit: true,
                inst_browser_pos: None,
                inst_browser_size: None,
                footswitch_actions: default_footswitch_actions(),
            },
        }
    }
}

/// Base config directory (~/.config/mini_midi_synth or Android internal).
pub fn app_config_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        ANDROID_DATA_DIR.get().cloned()
    }
    #[cfg(not(target_os = "android"))]
    {
        dirs::config_dir().map(|d| d.join("mini_midi_synth"))
    }
}

/// Base data directory (~/.local/share/mini_midi_synth or Android internal).
pub fn app_data_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        ANDROID_DATA_DIR.get().cloned()
            .unwrap_or_else(|| PathBuf::from("."))
    }
    #[cfg(not(target_os = "android"))]
    {
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("mini_midi_synth")
    }
}

fn config_path() -> Option<PathBuf> {
    app_config_dir().map(|d| d.join("config.json"))
}

/// Writes `contents` to `path` atomically: a crash mid-write leaves either the
/// old file or the new one, never a truncated one. Android kills backgrounded
/// processes without warning, which makes this more than theoretical.
pub fn write_atomic(path: &std::path::Path, contents: &str) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, contents)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

impl Config {
    pub fn load() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        let Ok(contents) = fs::read_to_string(&path) else {
            return Self::default();
        };

        match serde_json::from_str::<Config>(&contents) {
            Ok(mut config) => {
                // Legacy root_only → note_mode read-side map (TC3).
                for st in &mut config.ui.parts_state { st.migrate_legacy_root_only(); }
                // Footswitch-раскладка: ровно 4 валидных имени.
                normalize_footswitch_actions(&mut config.ui.footswitch_actions);
                config
            }
            Err(e) => {
                // Keep the unparseable file. Autosave would overwrite it two
                // seconds later and the user's settings would be gone for good.
                let backup = path.with_extension("json.bad");
                let _ = fs::write(&backup, &contents);
                log::warn!(
                    "[config] {} is not valid JSON ({e}); starting from defaults, original kept at {}",
                    path.display(),
                    backup.display()
                );
                eprintln!(
                    "[config] Could not parse {}: {e}\n[config] Original saved as {}",
                    path.display(),
                    backup.display()
                );
                Self::default()
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        let Some(path) = config_path() else {
            anyhow::bail!("Could not determine config directory");
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        write_atomic(&path, &json)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sf2_settings_default_block_size_is_not_zero() {
        assert_eq!(crate::config::Sf2Settings::default().block_size, 8);
    }

    #[test]
    fn legacy_config_with_looper_sync_bpm_key_parses() {
        // TC17: pre-S5 config files carry the removed key; serde must ignore it.
        let json = r#"{
            "audio": { "backend": "JACK", "sample_rate": 48000, "buffer_size": 256 },
            "midi": { "port_name": null },
            "ui": { "window_width": 1280.0, "window_height": 800.0, "last_preset": null, "looper_sync_bpm": false }
        }"#;
        let cfg: Config = serde_json::from_str(json).expect("legacy config must parse");
        assert_eq!(cfg.audio.sample_rate, 48000);
    }

    #[test]
    fn midi_port_names_migration_from_legacy_option() {
        // Миграция port_name: Option<String> → port_names: Vec<String>.
        // Some(n) → [n].
        let legacy_some: MidiSettings = serde_json::from_str(r#"{"port_name": "SMK-37 Pro"}"#)
            .expect("legacy Some(port_name) must parse");
        assert_eq!(legacy_some.port_names, vec!["SMK-37 Pro".to_string()]);
        // None → [].
        let legacy_none: MidiSettings =
            serde_json::from_str(r#"{"port_name": null}"#).expect("legacy None must parse");
        assert!(legacy_none.port_names.is_empty());
        // Новый формат → как есть.
        let new_fmt: MidiSettings = serde_json::from_str(
            r#"{"port_names": ["SMK-37 Pro", "FootCtrl Plus"]}"#,
        )
        .expect("new port_names must parse");
        assert_eq!(
            new_fmt.port_names,
            vec!["SMK-37 Pro".to_string(), "FootCtrl Plus".to_string()]
        );
        // Пустой → [].
        let empty: MidiSettings =
            serde_json::from_str(r#"{"port_names": []}"#).expect("empty port_names must parse");
        assert!(empty.port_names.is_empty());
        // Round-trip: новый файл пишет только port_names.
        let saved = serde_json::to_string(&legacy_some).expect("serialize");
        assert!(saved.contains(r#""port_names":["SMK-37 Pro"]"#), "{saved}");
        assert!(!saved.contains("port_name\""), "legacy key must not be written: {saved}");
    }

    #[test]
    fn legacy_root_only_migrates_to_bass() {
        // TC3: старый конфиг с root_only: true (без note_mode) → Bass;
        // root_only: false → Poly. Новый конфиг пишет только note_mode.
        let legacy_on: PartUiState =
            serde_json::from_str(r#"{"root_only": true}"#).expect("legacy part state must parse");
        let mut st = legacy_on;
        st.migrate_legacy_root_only();
        assert_eq!(st.note_mode, crate::synth::NOTE_MODE_BASS, "root_only:true must map to Bass");

        let mut off: PartUiState =
            serde_json::from_str(r#"{"root_only": false}"#).expect("legacy part state must parse");
        off.migrate_legacy_root_only();
        assert_eq!(off.note_mode, crate::synth::NOTE_MODE_POLY, "root_only:false must stay Poly");

        // Round-trip: новый файл не содержит legacy-поля.
        let saved = serde_json::to_string(&st).expect("serialize");
        assert!(!saved.contains("root_only"), "legacy field must not be written: {saved}");
        assert!(saved.contains(r#""note_mode":1"#), "Bass mode must persist: {saved}");
    }

    #[test]
    fn footswitch_actions_custom_config_maps_to_ids() {
        // Кастомный config → после init RT-копия движка = кастом
        // (строки → FS_*-id той же длины 4).
        let json = r#"{
            "audio": { "backend": "JACK", "sample_rate": 48000, "buffer_size": 256 },
            "midi": { "port_names": [] },
            "ui": {
                "window_width": 1280.0, "window_height": 800.0,
                "footswitch_actions": ["Mute", "Rec", "Tap Tempo", "Oct Up"]
            }
        }"#;
        let cfg: Config = serde_json::from_str(json).expect("custom config must parse");
        assert_eq!(
            footswitch_action_ids(&cfg.ui),
            [crate::synth::FS_MUTE, crate::synth::FS_REC, crate::synth::FS_TAP_TEMPO, crate::synth::FS_OCT_UP],
            "custom layout must map to engine ids"
        );
        // Негатив: короткий список пэдится «Off», длинный срезается,
        // неизвестное имя → Off (config не валится).
        let bad: Config = serde_json::from_str(
            r#"{"audio": {"backend":"JACK","sample_rate":48000,"buffer_size":256},
                "midi": {"port_names": []},
                "ui": {"window_width": 1.0, "window_height": 1.0,
                       "footswitch_actions": ["Rec", "Nonsense"]}}"#,
        ).expect("short/unknown list must not fail the whole config");
        let mut acts = bad.ui.footswitch_actions.clone();
        normalize_footswitch_actions(&mut acts);
        assert_eq!(acts, vec!["Rec", "Off", "Off", "Off"]);
        let mut long = ["Rec"; 6].iter().map(|s| s.to_string()).collect::<Vec<_>>();
        normalize_footswitch_actions(&mut long);
        assert_eq!(long.len(), 4);
        // Дефолт (поле отсутствует) = Rec/Tap/OctDown/OctUp.
        let no_field: Config = serde_json::from_str(
            r#"{"audio": {"backend":"JACK","sample_rate":48000,"buffer_size":256},
                "midi": {"port_names": []},
                "ui": {"window_width": 1.0, "window_height": 1.0}}"#,
        ).expect("missing footswitch_actions must default");
        assert_eq!(
            footswitch_action_ids(&no_field.ui),
            [crate::synth::FS_REC, crate::synth::FS_TAP_TEMPO, crate::synth::FS_OCT_DOWN, crate::synth::FS_OCT_UP],
        );
    }
}

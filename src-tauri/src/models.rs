use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioMode {
    SystemAndMicSeparate,
    SystemAndMicMixed,
    SystemOnly,
    PerApp,
}

impl Default for AudioMode {
    fn default() -> Self {
        Self::SystemAndMicSeparate
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Default for NotificationCorner {
    fn default() -> Self {
        Self::TopRight
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TrimMode {
    LosslessFast,
    AccurateReencode,
}

impl Default for TrimMode {
    fn default() -> Self {
        Self::LosslessFast
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SaveBehavior {
    NewCopy,
    Overwrite,
}

impl Default for SaveBehavior {
    fn default() -> Self {
        Self::NewCopy
    }
}

fn default_bookmark_hotkey() -> String {
    "Alt+F8".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySettings {
    pub save_clip: String,
    pub toggle_recording: String,
    #[serde(default = "default_bookmark_hotkey")]
    pub add_bookmark: String,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            save_clip: "Alt+F10".to_string(),
            toggle_recording: "Alt+F9".to_string(),
            add_bookmark: default_bookmark_hotkey(),
        }
    }
}

fn default_gamepad_combo() -> String {
    "LB+RB+Back".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureSettings {
    pub duration_seconds: u32,
    pub resolution: String, // "source", "1440p", "1080p", "720p"
    pub fps: u32,
    pub encoder: String, // "auto", "h264_nvenc", "h264_amf", "h264_qsv", "libx264"
    pub bitrate_mbps: u32,
    pub monitor_index: usize,
    pub auto_start_buffer: bool,
    pub audio_mode: AudioMode,
    pub mic_device: Option<String>,
    pub output_device: Option<String>,
    pub system_volume: f32,
    pub mic_volume: f32,
    pub mic_muted: bool,
    pub target_app: Option<String>,
    #[serde(default)]
    pub target_apps: Vec<String>,
    #[serde(default)]
    pub hdr_to_sdr: bool,
    #[serde(default)]
    pub start_with_windows: bool,
    #[serde(default = "default_true")]
    pub start_in_tray: bool,
    #[serde(default)]
    pub gamepad_combo_enabled: bool,
    #[serde(default = "default_gamepad_combo")]
    pub gamepad_combo: String,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            duration_seconds: 30,
            resolution: "source".to_string(),
            fps: 60,
            encoder: "auto".to_string(),
            bitrate_mbps: 20,
            monitor_index: 0,
            auto_start_buffer: false,
            audio_mode: AudioMode::SystemAndMicSeparate,
            mic_device: None,
            output_device: None,
            system_volume: 1.0,
            mic_volume: 1.0,
            mic_muted: false,
            target_app: None,
            target_apps: Vec::new(),
            hdr_to_sdr: false,
            start_with_windows: false,
            start_in_tray: true,
            gamepad_combo_enabled: false,
            gamepad_combo: default_gamepad_combo(),
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSettings {
    pub destination_folder: String,
    pub group_by_game: bool,
    #[serde(default = "default_true")]
    pub group_library_by_game: bool,
    pub filename_template: String,
    #[serde(default)]
    pub discord_webhook_url: Option<String>,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            destination_folder: String::new(), // populated with Videos\GameClips
            group_by_game: false,
            group_library_by_game: true,
            filename_template: "{game}_{yyyy-MM-dd}_{HH-mm-ss}".to_string(),
            discord_webhook_url: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationSettings {
    pub enabled: bool,
    pub position: NotificationCorner,
    pub monitor: String, // "primary", "captured", or numeric index string
    pub duration_ms: u64,
    pub margin_px: i32,
    pub play_sound: bool,
    pub sound_volume: f32,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            position: NotificationCorner::TopRight,
            monitor: "captured".to_string(),
            duration_ms: 3500,
            margin_px: 20,
            play_sound: true,
            sound_volume: 0.6,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrimSettings {
    pub default_mode: TrimMode,
    pub save_behavior: SaveBehavior,
}

impl Default for TrimSettings {
    fn default() -> Self {
        Self {
            default_mode: TrimMode::LosslessFast,
            save_behavior: SaveBehavior::NewCopy,
        }
    }
}

fn default_voice_phrases() -> Vec<String> {
    vec!["PeakFrame, clip that".to_string()]
}

fn default_voice_model() -> String {
    "whisper-base-en".to_string()
}

fn default_voice_language() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoClipSettings {
    pub enabled: bool,
    pub after_roll_secs: u32,
    pub cooldown_secs: u32,
    pub mic_hype_enabled: bool,
    pub mic_hype_threshold_db: f32,
    pub mic_hype_hold_ms: u32,
    pub mic_laughter_enabled: bool,
    pub mic_laughter_confidence: f32,
    #[serde(default = "default_true")]
    pub voice_command_enabled: bool,
    #[serde(default = "default_voice_phrases")]
    pub voice_command_phrases: Vec<String>,
    #[serde(default = "default_voice_model")]
    pub voice_command_model: String,
    #[serde(default = "default_voice_language")]
    pub voice_command_language: String,
}

impl Default for AutoClipSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            after_roll_secs: 4,
            cooldown_secs: 20,
            mic_hype_enabled: true,
            mic_hype_threshold_db: -14.0,
            mic_hype_hold_ms: 350,
            mic_laughter_enabled: false,
            mic_laughter_confidence: 0.55,
            voice_command_enabled: true,
            voice_command_phrases: default_voice_phrases(),
            voice_command_model: default_voice_model(),
            voice_command_language: default_voice_language(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub hotkeys: HotkeySettings,
    pub capture: CaptureSettings,
    pub storage: StorageSettings,
    pub notifications: NotificationSettings,
    pub trim: TrimSettings,
    #[serde(default)]
    pub auto_clip: AutoClipSettings,
    #[serde(default)]
    pub onboarding_completed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipEntry {
    pub id: String,
    pub file_path: String,
    pub thumbnail_path: Option<String>,
    pub title: String,
    pub source_app: Option<String>,
    pub duration_ms: u64,
    pub file_size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub audio_tracks: u32,
    pub has_separate_mic_track: bool,
    pub parent_clip_id: Option<String>,
    pub trigger_reason: Option<String>,
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub bookmarks: Vec<f64>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    pub buffer_running: bool,
    pub buffer_paused: bool,
    pub manual_recording: bool,
    pub manual_elapsed_secs: u64,
    #[serde(default)]
    pub manual_bookmarks: Vec<f64>,
    pub active_encoder: String,
    pub capture_backend: String,
    pub buffer_segments: usize,
    pub buffer_duration_secs: u32,
    pub buffer_seconds: f64,
    pub buffer_ram_mb: f64,
    pub live_fps: f32,
    pub dropped_frames: u64,
    pub last_error: Option<String>,
    pub low_disk_warning: Option<String>,
    pub audio_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub scale_factor: f64,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub kind: String, // "input" or "output"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningAppInfo {
    pub pid: u32,
    pub process_name: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncoderInfo {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub hardware: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub path: String,
    pub exists: bool,
    pub writable: bool,
    pub free_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCapabilities {
    pub ffmpeg_found: bool,
    pub ffprobe_found: bool,
    pub ffmpeg_version: String,
    pub encoders: Vec<EncoderInfo>,
    pub ddagrab_available: bool,
    pub monitors: Vec<MonitorInfo>,
    pub input_devices: Vec<AudioDeviceInfo>,
    pub output_devices: Vec<AudioDeviceInfo>,
    pub running_apps: Vec<RunningAppInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToastPayload {
    pub kind: String, // "saved" | "rec_start" | "rec_stop" | "info" | "error"
    pub title: String,
    pub subtitle: String,
    pub duration_ms: u64,
    pub play_sound: bool,
    pub sound_volume: f32,
}

fn default_one_f32() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioTrackInfo {
    pub index: u32,
    pub label: String,
    pub kind: String, // "mixed" | "game" | "app" | "mic"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioMuteSegment {
    pub start_secs: f64,
    pub end_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioLayerEdit {
    pub track_index: u32,
    #[serde(default)]
    pub muted: bool,
    #[serde(default = "default_one_f32")]
    pub volume: f32,
    #[serde(default)]
    pub muted_segments: Vec<AudioMuteSegment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrimRequest {
    pub clip_id: String,
    pub start_secs: f64,
    pub end_secs: f64,
    pub mode: TrimMode,
    pub save_behavior: SaveBehavior,
    pub mute_mic_track: bool,
    pub output_name: Option<String>,
    #[serde(default)]
    pub vertical_crop: bool,
    #[serde(default)]
    pub caption_text: Option<String>,
    #[serde(default)]
    pub caption_position: Option<String>, // "bottom" | "top" | "center"
    #[serde(default)]
    pub target_size_mb: Option<u32>,
    #[serde(default)]
    pub muted_audio_segments: Vec<AudioMuteSegment>,
    #[serde(default)]
    pub mute_all_audio: bool,
    #[serde(default)]
    pub audio_layer_edits: Vec<AudioLayerEdit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipWaveform {
    pub peaks: Vec<f32>,
    pub duration_secs: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoTriggerLog {
    pub id: String,
    pub timestamp: String,
    pub game_name: String,
    pub trigger_label: String,
    pub detail: String,
    pub clip_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioPrediction {
    pub label: String,
    pub score: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiModelInfo {
    pub id: String,
    pub name: String,
    pub kind: String, // "runtime" | "speech" | "laughter" | "legacy"
    pub language_badge: Option<String>,
    pub runtime_badge: Option<String>,
    pub recommended: bool,
    pub description: String,
    pub expected_size_label: String,
    pub installed: bool,
    pub loaded: bool,
    pub active: bool,
    pub size_bytes: u64,
    pub file_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDownloadProgress {
    pub model_id: String,
    pub stage: String, // "downloading_runtime" | "extracting" | "downloading" | "loading"
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTestResult {
    pub transcript: String,
    pub matched_phrase: Option<String>,
    pub elapsed_ms: u64,
    pub peak_db: f32,
    pub audio_duration_ms: u64,
    pub model_id: String,
    pub model_label: String,
    pub language: String,
    pub status: String, // "matched" | "no_match" | "no_speech"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoClipStatus {
    pub active: bool,
    pub mic_test_active: bool,
    pub voice_test_recording: bool,
    pub mic_test_error: Option<String>,
    pub mic_level_db: f32,
    pub laughter_score: f32,
    pub top_audio_class: String,
    pub top_predictions: Vec<AudioPrediction>,
    pub yamnet_installed: bool,
    pub yamnet_loaded: bool,
    pub speech_model_installed: bool,
    pub speech_model_loaded: bool,
    pub installed_speech_models: Vec<String>,
    pub speech_model_id: String,
    pub speech_model_label: String,
    pub speech_engine_backend: String,
    pub speech_error: Option<String>,
    pub last_voice_transcript: Option<String>,
    pub last_voice_matched_phrase: Option<String>,
    pub last_voice_latency_ms: Option<u64>,
    pub cooldown_remaining_secs: u32,
    pub pending_after_roll: Option<String>,
    pub recent_triggers: Vec<AutoTriggerLog>,
    #[serde(default)]
    pub active_downloads: HashMap<String, ModelDownloadProgress>,
}

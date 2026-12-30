use crate::models::{AppSettings, StorageInfo};
use crate::windows_util;
use chrono::Local;
use directories::{ProjectDirs, UserDirs};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static APP_DATA_DIR_CACHE: OnceLock<PathBuf> = OnceLock::new();

pub fn app_data_dir() -> PathBuf {
    APP_DATA_DIR_CACHE
        .get_or_init(|| {
            if let Some(proj) = ProjectDirs::from("com", "PeakFrame", "PeakFrame") {
                let dir = proj.data_local_dir().to_path_buf();
                let _ = fs::create_dir_all(&dir);
                migrate_legacy_data_if_needed(&dir);
                return dir;
            }
            let fallback = std::env::temp_dir().join("PeakFrame");
            let _ = fs::create_dir_all(&fallback);
            fallback
        })
        .clone()
}

/// Automatically copy settings.json, clips.db, thumbnails/, and game_icons/ from the old
/// ProjectGameClip folder on first launch of PeakFrame so existing settings and library persist.
fn migrate_legacy_data_if_needed(new_dir: &Path) {
    if new_dir.join("settings.json").exists() {
        return;
    }
    let Some(old_proj) = ProjectDirs::from("com", "ProjectGameClip", "ProjectGameClip") else {
        return;
    };
    let old_dir = old_proj.data_local_dir();
    if !old_dir.exists() || old_dir == new_dir {
        return;
    }

    for file in ["settings.json", "clips.db"] {
        let src = old_dir.join(file);
        let dst = new_dir.join(file);
        if src.exists() && !dst.exists() {
            let _ = fs::copy(&src, &dst);
        }
    }
    for sub in ["thumbnails", "game_icons"] {
        let src_sub = old_dir.join(sub);
        let dst_sub = new_dir.join(sub);
        if src_sub.exists() {
            let _ = fs::create_dir_all(&dst_sub);
            if let Ok(entries) = fs::read_dir(&src_sub) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Some(name) = p.file_name() {
                            let target = dst_sub.join(name);
                            if !target.exists() {
                                let _ = fs::copy(&p, &target);
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn settings_path() -> PathBuf {
    app_data_dir().join("settings.json")
}

pub fn thumbnails_dir() -> PathBuf {
    let dir = app_data_dir().join("thumbnails");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn game_icons_dir() -> PathBuf {
    let dir = app_data_dir().join("game_icons");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn ffmpeg_bin_dir() -> PathBuf {
    let dir = app_data_dir().join("bin");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn audio_preview_dir() -> PathBuf {
    let dir = app_data_dir().join("audio_preview");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn models_dir() -> PathBuf {
    static MODELS_DIR: OnceLock<PathBuf> = OnceLock::new();
    MODELS_DIR
        .get_or_init(|| {
            let dir = app_data_dir().join("models");
            let _ = fs::create_dir_all(&dir);
            dir
        })
        .clone()
}

pub fn yamnet_model_path() -> PathBuf {
    models_dir().join("yamnet.onnx")
}

pub fn whisper_bin_dir() -> PathBuf {
    let dir = models_dir().join("whisper-bin");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

pub fn sherpa_bin_dir() -> PathBuf {
    let dir = models_dir().join("sherpa-bin");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

pub fn sherpa_model_dir(model_id: &str) -> PathBuf {
    models_dir().join(model_id)
}

pub fn whisper_model_path(model_id: &str) -> PathBuf {
    match model_id {
        "whisper-base-en" | "base.en" => models_dir().join("ggml-base.en-q5_1.bin"),
        "whisper-small-en" | "small.en" => models_dir().join("ggml-small.en-q5_1.bin"),
        "whisper-base" | "base" => models_dir().join("ggml-base-q5_1.bin"),
        "whisper-small" | "small" => models_dir().join("ggml-small-q5_1.bin"),
        "large-v3-turbo" => models_dir().join("ggml-large-v3-turbo-q5_0.bin"),
        _ => models_dir().join("ggml-small-q5_1.bin"),
    }
}

pub fn db_path() -> PathBuf {
    app_data_dir().join("clips.db")
}

pub fn default_destination_folder() -> String {
    if let Some(user_dirs) = UserDirs::new() {
        let videos = user_dirs
            .video_dir()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| user_dirs.home_dir().join("Videos"));
        return videos.join("GameClips").to_string_lossy().to_string();
    }
    "C:\\Videos\\GameClips".to_string()
}

pub fn load_settings() -> AppSettings {
    let path = settings_path();
    let mut settings = if path.exists() {
        match fs::read_to_string(&path) {
            Ok(raw) => serde_json::from_str::<AppSettings>(&raw).unwrap_or_default(),
            Err(_) => AppSettings::default(),
        }
    } else {
        AppSettings::default()
    };

    if settings.storage.destination_folder.trim().is_empty() {
        settings.storage.destination_folder = default_destination_folder();
    }

    // One-time gentle bump for older installs that had the legacy 0.35 laughter threshold
    if (settings.auto_clip.mic_laughter_confidence - 0.35).abs() < 0.001 {
        settings.auto_clip.mic_laughter_confidence = 0.55;
    }

    normalize_settings(&mut settings);
    ensure_destination_folder(&mut settings);
    let _ = save_settings(&settings);
    settings
}

/// Auto-recover if the configured destination folder is on an unplugged drive or unwritable.
pub fn ensure_destination_folder(settings: &mut AppSettings) {
    let dst = PathBuf::from(&settings.storage.destination_folder);
    if fs::create_dir_all(&dst).is_err() || !check_writable(&dst) {
        let fallback = default_destination_folder();
        let _ = fs::create_dir_all(&fallback);
        settings.storage.destination_folder = fallback;
    }
}

pub fn normalize_settings(settings: &mut AppSettings) {
    settings.capture.duration_seconds = settings.capture.duration_seconds.clamp(5, 600);
    settings.capture.fps = match settings.capture.fps {
        0..=45 => 30,
        46..=90 => 60,
        _ => 120,
    };
    settings.capture.bitrate_mbps = settings.capture.bitrate_mbps.clamp(2, 120);
    settings.capture.system_volume = settings.capture.system_volume.clamp(0.0, 2.0);
    settings.capture.mic_volume = settings.capture.mic_volume.clamp(0.0, 2.0);
    // Migrate legacy single target_app into target_apps and deduplicate
    if settings.capture.target_apps.is_empty() {
        if let Some(ref legacy) = settings.capture.target_app {
            let trimmed = legacy.trim();
            if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("__foreground__") {
                settings.capture.target_apps.push(trimmed.to_string());
            }
        }
    }
    let mut seen_apps = std::collections::HashSet::new();
    settings.capture.target_apps.retain(|a| {
        let t = a.trim();
        !t.is_empty() && seen_apps.insert(t.to_ascii_lowercase())
    });
    if settings.capture.gamepad_combo.trim().is_empty() {
        settings.capture.gamepad_combo = "LB+RB+Back".to_string();
    }
    if settings.hotkeys.add_bookmark.trim().is_empty() {
        settings.hotkeys.add_bookmark = "Alt+F8".to_string();
    }
    settings.notifications.duration_ms = settings.notifications.duration_ms.clamp(1500, 10000);
    settings.notifications.margin_px = settings.notifications.margin_px.clamp(0, 120);
    settings.notifications.sound_volume = settings.notifications.sound_volume.clamp(0.0, 1.0);
    if settings.storage.filename_template.trim().is_empty() {
        settings.storage.filename_template = "{game}_{yyyy-MM-dd}_{HH-mm-ss}".to_string();
    }
    if let Some(ref url) = settings.storage.discord_webhook_url {
        if url.trim().is_empty() {
            settings.storage.discord_webhook_url = None;
        }
    }

    // Normalize Auto-Clip settings and ensure every catalog game has defaults
    settings.auto_clip.after_roll_secs = settings.auto_clip.after_roll_secs.clamp(0, 15);
    settings.auto_clip.cooldown_secs = settings.auto_clip.cooldown_secs.clamp(5, 120);
    settings.auto_clip.mic_hype_threshold_db =
        settings.auto_clip.mic_hype_threshold_db.clamp(-35.0, -2.0);
    settings.auto_clip.mic_hype_hold_ms = settings.auto_clip.mic_hype_hold_ms.clamp(150, 2000);
    settings.auto_clip.mic_laughter_confidence =
        settings.auto_clip.mic_laughter_confidence.clamp(0.20, 0.90);
    if !yamnet_model_path().exists() {
        settings.auto_clip.mic_laughter_enabled = false;
    }
    settings.auto_clip.voice_command_language = "auto".to_string();
    let canonical_model =
        crate::speech::canonical_model_id(&settings.auto_clip.voice_command_model).to_string();
    if crate::speech::is_valid_model_id(&canonical_model) {
        settings.auto_clip.voice_command_model = canonical_model;
    } else {
        settings.auto_clip.voice_command_model = "whisper-base-en".to_string();
    }
    settings
        .auto_clip
        .voice_command_phrases
        .retain(|p| !p.trim().is_empty());
    if settings.auto_clip.voice_command_phrases.is_empty() {
        settings.auto_clip.voice_command_phrases = vec!["PeakFrame, clip that".to_string()];
    }
}

pub fn save_settings(settings: &AppSettings) -> Result<(), String> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create config dir: {e}"))?;
    }
    let json = serde_json::to_string_pretty(settings)
        .map_err(|e| format!("Failed to serialize settings: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Failed to write settings.json: {e}"))
}

pub fn inspect_storage(path_str: &str) -> StorageInfo {
    let path = PathBuf::from(path_str);
    let exists = path.exists();
    let writable = if exists {
        check_writable(&path)
    } else {
        fs::create_dir_all(&path)
            .map(|_| check_writable(&path))
            .unwrap_or(false)
    };
    let (free_bytes, total_bytes) = windows_util::disk_space(&path);
    StorageInfo {
        path: path_str.to_string(),
        exists: path.exists(),
        writable,
        free_bytes,
        total_bytes,
    }
}

pub fn low_disk_warning_for(path_str: &str) -> Option<String> {
    let (free_bytes, total_bytes) = windows_util::disk_space(Path::new(path_str));
    if total_bytes == 0 {
        return None;
    }
    const MIN_FREE_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GB
    if free_bytes < MIN_FREE_BYTES {
        let mb = free_bytes / (1024 * 1024);
        Some(format!(
            "Low disk space ({mb} MB free) in destination folder. Free up space or pick another drive."
        ))
    } else {
        None
    }
}

fn check_writable(dir: &Path) -> bool {
    let probe = dir.join(".pgc_write_test");
    match fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.').to_string();
    let collapsed: String = trimmed
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("_");
    let capped: String = collapsed.chars().take(60).collect();
    if capped.is_empty() {
        "Clip".to_string()
    } else {
        capped
    }
}

pub fn clean_game_name(raw: &str) -> String {
    let mut s = raw.replace('_', " ").trim().to_string();

    loop {
        let trimmed = s.trim_end();
        if let Some(open_idx) = trimmed.rfind('(') {
            if trimmed.ends_with(')') {
                let inner = &trimmed[open_idx + 1..trimmed.len() - 1].to_ascii_lowercase();
                let is_tech_tag = inner.contains("64-bit")
                    || inner.contains("32-bit")
                    || inner.contains("dx11")
                    || inner.contains("dx12")
                    || inner.contains("vulkan")
                    || inner.contains("opengl")
                    || inner.contains("cooked")
                    || inner.contains("shipping")
                    || inner.contains("x64")
                    || inner.contains("x86");
                if is_tech_tag {
                    s = trimmed[..open_idx].trim_end().to_string();
                    continue;
                }
            }
        }
        break;
    }

    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        "Clip".to_string()
    } else {
        collapsed
    }
}

pub fn format_clip_output_path(settings: &AppSettings, game_name: Option<&str>) -> PathBuf {
    let now = Local::now();
    let cleaned_game = game_name
        .filter(|g| !g.trim().is_empty())
        .map(clean_game_name)
        .unwrap_or_else(|| "Clip".to_string());
    let safe_game = sanitize_filename(&cleaned_game);

    let mut base_dir = PathBuf::from(&settings.storage.destination_folder);
    if fs::create_dir_all(&base_dir).is_err() || !check_writable(&base_dir) {
        base_dir = PathBuf::from(default_destination_folder());
        let _ = fs::create_dir_all(&base_dir);
    }
    if settings.storage.group_by_game {
        base_dir = base_dir.join(&safe_game);
        let _ = fs::create_dir_all(&base_dir);
    }

    let stem = settings
        .storage
        .filename_template
        .replace("{game}", &safe_game)
        .replace("{yyyy-MM-dd}", &now.format("%Y-%m-%d").to_string())
        .replace("{HH-mm-ss}", &now.format("%H-%M-%S").to_string())
        .replace("{date}", &now.format("%Y-%m-%d").to_string())
        .replace("{time}", &now.format("%H-%M-%S").to_string());
    let safe_stem = sanitize_filename(&stem);

    let mut candidate = base_dir.join(format!("{safe_stem}.mp4"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = base_dir.join(format!("{safe_stem}_{counter}.mp4"));
        counter += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_replaces_illegal_chars() {
        assert_eq!(sanitize_filename("Valorant: Ace/Clutch? *4K*"), "Valorant__Ace_Clutch___4K_");
        assert_eq!(sanitize_filename("   "), "Clip");
        assert_eq!(sanitize_filename("..."), "Clip");
        assert_eq!(sanitize_filename("My Highlight Clip"), "My_Highlight_Clip");
    }

    #[test]
    fn clean_game_name_strips_engine_tags() {
        assert_eq!(clean_game_name("Rocket_League_(64-bit,_DX11,_Cooked)"), "Rocket League");
        assert_eq!(clean_game_name("Fortnite (DX12) (64-bit)"), "Fortnite");
        assert_eq!(clean_game_name("Counter-Strike 2"), "Counter-Strike 2");
        assert_eq!(clean_game_name("Game (Remastered)"), "Game (Remastered)");
    }

    #[test]
    fn normalize_settings_clamps_ranges() {
        let mut s = AppSettings::default();
        s.capture.duration_seconds = 1;
        s.capture.fps = 240;
        s.capture.bitrate_mbps = 500;
        s.notifications.duration_ms = 100;
        s.notifications.margin_px = -10;
        s.notifications.sound_volume = 5.0;
        s.storage.filename_template = "  ".to_string();
        s.auto_clip.voice_command_model = "invalid".to_string();
        s.auto_clip.voice_command_language = "zz".to_string();

        normalize_settings(&mut s);

        assert_eq!(s.capture.duration_seconds, 5);
        assert_eq!(s.capture.fps, 120);
        assert_eq!(s.capture.bitrate_mbps, 120);
        assert_eq!(s.notifications.duration_ms, 1500);
        assert_eq!(s.notifications.margin_px, 0);
        assert_eq!(s.notifications.sound_volume, 1.0);
        assert_eq!(s.storage.filename_template, "{game}_{yyyy-MM-dd}_{HH-mm-ss}");
        assert_eq!(s.auto_clip.voice_command_model, "whisper-base-en");
        assert_eq!(s.auto_clip.voice_command_language, "auto");
    }
}

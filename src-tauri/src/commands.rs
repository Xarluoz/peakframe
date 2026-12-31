use crate::audio;
use crate::auto_clip::{self, AutoClipEngine};
use crate::capture::CaptureManager;
use crate::db::{self, ClipDb};
use crate::ffmpeg;
use crate::models::{
    AiModelInfo, AppSettings, AudioTrackInfo, AutoClipStatus, CaptureStatus, ClipEntry,
    ClipWaveform, ModelDownloadProgress, RunningAppInfo, SaveBehavior, StorageInfo,
    SystemCapabilities, ToastPayload, TrimMode, TrimRequest, VoiceTestResult,
};
use crate::settings;
use crate::windows_util;
use parking_lot::Mutex;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub struct AppState {
    pub settings: Mutex<AppSettings>,
    pub capture: Mutex<CaptureManager>,
    pub db: Mutex<ClipDb>,
    pub auto_clip: AutoClipEngine,
    pub last_save_at: Mutex<Option<Instant>>,
    pub toast_seq: AtomicU64,
}

pub fn show_toast(app: &AppHandle, state: &AppState, payload: ToastPayload, force: bool) {
    let notif = state.settings.lock().notifications.clone();
    let captured_mon = state.settings.lock().capture.monitor_index;
    if !notif.enabled && !force {
        return;
    }
    let Some(toast_win) = app.get_webview_window("toast") else {
        return;
    };

    windows_util::apply_toast_window_styles(&toast_win);
    windows_util::position_toast_window(app, &toast_win, &notif, captured_mon);

    let seq = state.toast_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = toast_win.show();
    let _ = app.emit_to("toast", "toast:show", &payload);

    let app_clone = app.clone();
    let dur = payload.duration_ms.max(1500) + 320;
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(dur));
        let st = app_clone.state::<AppState>();
        if st.toast_seq.load(Ordering::SeqCst) == seq {
            if let Some(w) = app_clone.get_webview_window("toast") {
                let _ = w.hide();
            }
        }
    });
}

pub fn register_hotkeys(app: &AppHandle, cfg: &AppSettings) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let save_str = cfg.hotkeys.save_clip.trim().to_string();
    let rec_str = cfg.hotkeys.toggle_recording.trim().to_string();
    let bm_str = cfg.hotkeys.add_bookmark.trim().to_string();

    let mut errors = Vec::new();

    if !save_str.is_empty() {
        match save_str.parse::<Shortcut>() {
            Ok(sc) => {
                if let Err(e) = gs.on_shortcut(sc, |app_handle, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let app_c = app_handle.clone();
                        std::thread::spawn(move || {
                            let _ = perform_save_clip(&app_c);
                        });
                    }
                }) {
                    errors.push(format!("Save Clip ({save_str}): {e}"));
                }
            }
            Err(e) => errors.push(format!("Invalid Save Clip hotkey '{save_str}': {e}")),
        }
    }

    if !rec_str.is_empty() && !rec_str.eq_ignore_ascii_case(&save_str) {
        match rec_str.parse::<Shortcut>() {
            Ok(sc) => {
                if let Err(e) = gs.on_shortcut(sc, |app_handle, _shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let app_c = app_handle.clone();
                        std::thread::spawn(move || {
                            let _ = perform_toggle_manual(&app_c);
                        });
                    }
                }) {
                    errors.push(format!("Toggle Recording ({rec_str}): {e}"));
                }
            }
            Err(e) => errors.push(format!("Invalid Recording hotkey '{rec_str}': {e}")),
        }
    } else if !rec_str.is_empty() && rec_str.eq_ignore_ascii_case(&save_str) {
        errors.push("Save Clip and Toggle Recording hotkeys cannot be the same.".to_string());
    }

    if !bm_str.is_empty()
        && !bm_str.eq_ignore_ascii_case(&save_str)
        && !bm_str.eq_ignore_ascii_case(&rec_str)
    {
        if let Ok(sc) = bm_str.parse::<Shortcut>() {
            let _ = gs.on_shortcut(sc, |app_handle, _shortcut, event| {
                if event.state() == ShortcutState::Pressed {
                    let app_c = app_handle.clone();
                    std::thread::spawn(move || {
                        let _ = perform_add_bookmark(&app_c);
                    });
                }
            });
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(" | "))
    }
}

pub fn perform_save_clip(app: &AppHandle) -> Result<ClipEntry, String> {
    perform_save_clip_with_trigger(app, None, None)
}

pub fn perform_save_clip_with_trigger(
    app: &AppHandle,
    trigger_reason: Option<String>,
    forced_game_name: Option<String>,
) -> Result<ClipEntry, String> {
    let state = app.state::<AppState>();

    // Debounce rapid double-presses
    {
        let mut last = state.last_save_at.lock();
        if let Some(prev) = *last {
            if prev.elapsed() < Duration::from_millis(800) {
                return Err("Please wait a moment before saving another clip.".to_string());
            }
        }
        *last = Some(Instant::now());
    }

    let cfg = state.settings.lock().clone();
    let (free_bytes, total_bytes) =
        windows_util::disk_space(Path::new(&cfg.storage.destination_folder));
    if total_bytes > 0 && free_bytes < 250 * 1024 * 1024 {
        let msg = "Less than 250 MB free on clip drive — cannot save clip.".to_string();
        show_toast(
            app,
            &state,
            ToastPayload {
                kind: "error".to_string(),
                title: "Low Disk Space".to_string(),
                subtitle: msg.clone(),
                duration_ms: cfg.notifications.duration_ms,
                play_sound: false,
                sound_volume: cfg.notifications.sound_volume,
            },
            false,
        );
        return Err(msg);
    }
    let game_name = forced_game_name.or_else(windows_util::active_window_title);
    let game_exe = windows_util::active_window_exe();
    let notif = cfg.notifications.clone();

    if let (Some(gname), Some(gexe)) = (game_name.clone(), game_exe) {
        let app_c = app.clone();
        std::thread::spawn(move || {
            cache_game_icon_from_source(&app_c, &gname, &gexe, false);
        });
    }

    // Instant visual confirmation (~30ms) right when the hotkey or trigger fires!
    let preview_title = game_name.as_deref().unwrap_or("Replay Clip");
    let toast_title = if let Some(ref reason) = trigger_reason {
        format!("Auto-Clip ({reason})")
    } else {
        "Clip Saved".to_string()
    };
    show_toast(
        app,
        &state,
        ToastPayload {
            kind: "saved".to_string(),
            title: toast_title,
            subtitle: format!("{preview_title} · {}s", cfg.capture.duration_seconds),
            duration_ms: notif.duration_ms,
            play_sound: notif.play_sound,
            sound_volume: notif.sound_volume,
        },
        false,
    );

    let res = state
        .capture
        .lock()
        .save_replay_clip(&cfg, game_name.clone());

    match res {
        Ok(path) => {
            let clip = db::build_clip_entry(&path, game_name, None, trigger_reason)?;
            state.db.lock().upsert(&clip)?;
            let _ = app.emit("clips:updated", &clip);
            Ok(clip)
        }
        Err(err) => {
            show_toast(
                app,
                &state,
                ToastPayload {
                    kind: "error".to_string(),
                    title: "Clip Save Failed".to_string(),
                    subtitle: err.clone(),
                    duration_ms: notif.duration_ms,
                    play_sound: false,
                    sound_volume: notif.sound_volume,
                },
                false,
            );
            Err(err)
        }
    }
}

pub fn perform_toggle_manual(app: &AppHandle) -> Result<Option<ClipEntry>, String> {
    let state = app.state::<AppState>();
    let cfg = state.settings.lock().clone();
    let is_recording = state.capture.lock().status(&cfg).manual_recording;
    let notif = cfg.notifications.clone();

    if is_recording {
        let (path, game_name, bookmarks) = state.capture.lock().stop_manual(&cfg)?;
        let clip =
            db::build_clip_entry_with_bookmarks(&path, game_name, None, None, bookmarks)?;
        state.db.lock().upsert(&clip)?;
        let _ = app.emit("clips:updated", &clip);
        let dur_s = (clip.duration_ms as f64 / 1000.0).round() as u64;
        show_toast(
            app,
            &state,
            ToastPayload {
                kind: "rec_stop".to_string(),
                title: "Recording Saved".to_string(),
                subtitle: format!("{} · {}s", clip.title, dur_s),
                duration_ms: notif.duration_ms,
                play_sound: notif.play_sound,
                sound_volume: notif.sound_volume,
            },
            false,
        );
        Ok(Some(clip))
    } else {
        let monitors = windows_util::enumerate_monitors(app);
        let game_name = windows_util::active_window_title();
        let game_exe = windows_util::active_window_exe();
        if let (Some(gname), Some(gexe)) = (game_name.clone(), game_exe) {
            let app_c = app.clone();
            std::thread::spawn(move || {
                cache_game_icon_from_source(&app_c, &gname, &gexe, false);
            });
        }
        state.capture.lock().start_manual(&cfg, &monitors, game_name)?;
        show_toast(
            app,
            &state,
            ToastPayload {
                kind: "rec_start".to_string(),
                title: "Recording Started".to_string(),
                subtitle: format!("Press {} to stop & save", cfg.hotkeys.toggle_recording),
                duration_ms: notif.duration_ms.min(2800),
                play_sound: notif.play_sound,
                sound_volume: notif.sound_volume,
            },
            false,
        );
        let _ = app.emit("status:updated", ());
        Ok(None)
    }
}

pub fn perform_add_bookmark(app: &AppHandle) -> Result<f64, String> {
    let state = app.state::<AppState>();
    let secs = state.capture.lock().add_manual_bookmark()?;
    let notif = state.settings.lock().notifications.clone();
    let mins = (secs as u64) / 60;
    let rem = (secs as u64) % 60;
    show_toast(
        app,
        &state,
        ToastPayload {
            kind: "info".to_string(),
            title: "Highlight Bookmark Added".to_string(),
            subtitle: format!("Marked at {mins:02}:{rem:02}"),
            duration_ms: 2200,
            play_sound: notif.play_sound,
            sound_volume: notif.sound_volume,
        },
        false,
    );
    let _ = app.emit("status:updated", ());
    Ok(secs)
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state.settings.lock().clone()
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    mut new_settings: AppSettings,
) -> Result<AppSettings, String> {
    settings::normalize_settings(&mut new_settings);
    let _ = std::fs::create_dir_all(&new_settings.storage.destination_folder);
    settings::save_settings(&new_settings)?;

    let prev = state.settings.lock().clone();
    let hotkeys_changed = prev.hotkeys.save_clip != new_settings.hotkeys.save_clip
        || prev.hotkeys.toggle_recording != new_settings.hotkeys.toggle_recording
        || prev.hotkeys.add_bookmark != new_settings.hotkeys.add_bookmark;
    let folder_changed =
        prev.storage.destination_folder != new_settings.storage.destination_folder;
    let autostart_changed = prev.capture.start_with_windows != new_settings.capture.start_with_windows
        || prev.capture.start_in_tray != new_settings.capture.start_in_tray;
    let speech_model_changed =
        prev.auto_clip.voice_command_model != new_settings.auto_clip.voice_command_model;

    *state.settings.lock() = new_settings.clone();

    if autostart_changed {
        let _ = windows_util::set_auto_start_windows(
            new_settings.capture.start_with_windows,
            new_settings.capture.start_in_tray,
        );
    }

    if hotkeys_changed {
        register_hotkeys(&app, &new_settings)?;
    }

    if speech_model_changed {
        let target_model = new_settings.auto_clip.voice_command_model.clone();
        if crate::speech::is_model_installed(&target_model) {
            let app_c = app.clone();
            std::thread::spawn(move || {
                let st = app_c.state::<AppState>();
                let _ = st.auto_clip.reload_speech(&target_model);
                let _ = app_c.emit("autoclip:updated", ());
            });
        }
    }

    if folder_changed {
        let _ = state
            .db
            .lock()
            .scan_folder(&new_settings.storage.destination_folder);
        let _ = app.emit("clips:updated", ());
    }

    // If buffer is running and key capture parameters changed, restart buffer cleanly
    let capture_changed = prev.capture.duration_seconds != new_settings.capture.duration_seconds
        || prev.capture.resolution != new_settings.capture.resolution
        || prev.capture.fps != new_settings.capture.fps
        || prev.capture.encoder != new_settings.capture.encoder
        || prev.capture.bitrate_mbps != new_settings.capture.bitrate_mbps
        || prev.capture.monitor_index != new_settings.capture.monitor_index
        || prev.capture.audio_mode != new_settings.capture.audio_mode
        || prev.capture.mic_device != new_settings.capture.mic_device
        || prev.capture.output_device != new_settings.capture.output_device
        || prev.capture.mic_muted != new_settings.capture.mic_muted
        || prev.capture.target_app != new_settings.capture.target_app
        || prev.capture.target_apps != new_settings.capture.target_apps
        || prev.capture.hdr_to_sdr != new_settings.capture.hdr_to_sdr;

    if capture_changed {
        let is_running = state.capture.lock().status(&new_settings).buffer_running;
        if is_running {
            let monitors = windows_util::enumerate_monitors(&app);
            state.capture.lock().start_buffer(&new_settings, &monitors)?;
        }
    }

    Ok(new_settings)
}

#[tauri::command]
pub fn get_system_capabilities(app: AppHandle, state: State<'_, AppState>) -> SystemCapabilities {
    let (ffmpeg_found, ffmpeg_version) = ffmpeg::ffmpeg_version();
    let ffprobe_found = ffmpeg::ffprobe_available();
    let encoders = state.capture.lock().detected_encoders.clone();
    let ddagrab_available = state.capture.lock().ddagrab_ok;
    let monitors = windows_util::enumerate_monitors(&app);
    let input_devices = audio::list_input_devices();
    let output_devices = audio::list_output_devices();
    let running_apps = windows_util::list_running_apps();

    SystemCapabilities {
        ffmpeg_found,
        ffprobe_found,
        ffmpeg_version,
        encoders,
        ddagrab_available,
        monitors,
        input_devices,
        output_devices,
        running_apps,
    }
}

#[tauri::command]
pub async fn install_ffmpeg(app: AppHandle) -> Result<SystemCapabilities, String> {
    let app_c = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        ffmpeg::install_ffmpeg_with_progress(&app_c)?;
        let encoders = ffmpeg::detect_encoders();
        let ddagrab_ok = ffmpeg::ddagrab_available();
        let state = app_c.state::<AppState>();
        {
            let mut cap = state.capture.lock();
            cap.detected_encoders = encoders.clone();
            cap.ddagrab_ok = ddagrab_ok;
        }
        let (ffmpeg_found, ffmpeg_version) = ffmpeg::ffmpeg_version();
        let ffprobe_found = ffmpeg::ffprobe_available();
        let monitors = windows_util::enumerate_monitors(&app_c);
        let input_devices = audio::list_input_devices();
        let output_devices = audio::list_output_devices();
        let running_apps = windows_util::list_running_apps();
        Ok(SystemCapabilities {
            ffmpeg_found,
            ffprobe_found,
            ffmpeg_version,
            encoders,
            ddagrab_available: ddagrab_ok,
            monitors,
            input_devices,
            output_devices,
            running_apps,
        })
    })
    .await
    .map_err(|e| format!("FFmpeg installation task failed: {e}"))?
}

#[tauri::command]
pub fn get_running_apps() -> Vec<RunningAppInfo> {
    windows_util::list_running_apps()
}

#[tauri::command]
pub fn add_manual_bookmark(app: AppHandle) -> Result<f64, String> {
    perform_add_bookmark(&app)
}

#[tauri::command]
pub fn start_native_drag(path: String) -> Result<(), String> {
    windows_util::start_native_file_drag(&path)
}

#[tauri::command]
pub fn get_clip_audio_tracks(
    state: State<'_, AppState>,
    clip_id: String,
) -> Result<Vec<AudioTrackInfo>, String> {
    let clip = state
        .db
        .lock()
        .get_by_id(&clip_id)?
        .ok_or_else(|| "Clip not found.".to_string())?;
    Ok(ffmpeg::probe_audio_tracks(Path::new(&clip.file_path)))
}

#[tauri::command]
pub fn get_clip_waveform(
    state: State<'_, AppState>,
    clip_id: String,
    track_index: Option<u32>,
) -> Result<ClipWaveform, String> {
    let clip = state
        .db
        .lock()
        .get_by_id(&clip_id)?
        .ok_or_else(|| "Clip not found.".to_string())?;
    ffmpeg::extract_waveform_peaks(Path::new(&clip.file_path), track_index.unwrap_or(0), 140)
}

#[tauri::command]
pub fn extract_audio_track_preview(
    state: State<'_, AppState>,
    clip_id: String,
    track_index: u32,
) -> Result<String, String> {
    let clip = state
        .db
        .lock()
        .get_by_id(&clip_id)?
        .ok_or_else(|| "Clip not found.".to_string())?;
    ffmpeg::extract_audio_track_preview(Path::new(&clip.file_path), &clip.id, track_index)
}

#[tauri::command]
pub fn compress_clip_for_discord(
    app: AppHandle,
    state: State<'_, AppState>,
    clip_id: String,
    target_size_mb: f64,
) -> Result<ClipEntry, String> {
    let source = state
        .db
        .lock()
        .get_by_id(&clip_id)?
        .ok_or_else(|| "Source clip not found.".to_string())?;
    let dur_secs = (source.duration_ms as f64 / 1000.0).max(0.5);
    let original_bytes = std::fs::metadata(&source.file_path)
        .map(|m| m.len())
        .unwrap_or(source.file_size_bytes);
    let target_mb = ffmpeg::validate_target_size_mb(
        target_size_mb,
        original_bytes,
        dur_secs,
        source.audio_tracks > 0,
    )?;
    let req = TrimRequest {
        clip_id: source.id.clone(),
        start_secs: 0.0,
        end_secs: dur_secs,
        mode: TrimMode::AccurateReencode,
        save_behavior: SaveBehavior::NewCopy,
        mute_mic_track: false,
        output_name: Some(format!("{}_{}", source.title, ffmpeg::format_mb_tag(target_mb))),
        vertical_crop: false,
        caption_text: None,
        caption_position: None,
        target_size_mb: Some(target_mb),
        muted_audio_segments: Vec::new(),
        mute_all_audio: false,
        audio_layer_edits: Vec::new(),
    };
    trim_clip(app, state, req)
}

#[tauri::command]
pub fn upload_clip_to_discord(
    app: AppHandle,
    state: State<'_, AppState>,
    clip_id: String,
) -> Result<String, String> {
    let cfg = state.settings.lock().clone();
    let webhook = cfg
        .storage
        .discord_webhook_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            "No Discord Webhook URL configured. Add one in Settings → Destination & Naming."
                .to_string()
        })?
        .to_string();
    if !webhook.starts_with("https://discord.com/api/webhooks/")
        && !webhook.starts_with("https://discordapp.com/api/webhooks/")
    {
        return Err("Invalid Discord Webhook URL (must start with https://discord.com/api/webhooks/).".to_string());
    }

    let source = state
        .db
        .lock()
        .get_by_id(&clip_id)?
        .ok_or_else(|| "Clip not found.".to_string())?;

    let mut upload_path = std::path::PathBuf::from(&source.file_path);
    let mut temp_compressed: Option<std::path::PathBuf> = None;

    // Discord free upload limit is 10 MB — auto-compress to < 10 MB temp file if clip is larger!
    const DISCORD_SAFE_BYTES: u64 = 9_600_000;
    if source.file_size_bytes > DISCORD_SAFE_BYTES {
        let encoder = {
            let cap = state.capture.lock();
            ffmpeg::resolve_encoder(&cfg.capture.encoder, &cap.detected_encoders)
        };
        let req = TrimRequest {
            clip_id: source.id.clone(),
            start_secs: 0.0,
            end_secs: (source.duration_ms as f64 / 1000.0).max(0.5),
            mode: TrimMode::AccurateReencode,
            save_behavior: SaveBehavior::NewCopy,
            mute_mic_track: false,
            output_name: Some(format!(".pf_discord_{}", uuid::Uuid::new_v4())),
            vertical_crop: false,
            caption_text: None,
            caption_position: None,
            target_size_mb: Some(9.0),
            muted_audio_segments: Vec::new(),
            mute_all_audio: false,
            audio_layer_edits: Vec::new(),
        };
        let compressed =
            ffmpeg::trim_clip(Path::new(&source.file_path), source.audio_tracks, &req, &encoder)?;
        upload_path = compressed.clone();
        temp_compressed = Some(compressed);
    }

    let payload = serde_json::json!({
        "content": format!("**{}**{}", source.title, source.source_app.as_deref().map(|g| format!(" · {g}")).unwrap_or_default())
    })
    .to_string();

    let file_arg = format!("files[0]=@{}", upload_path.to_string_lossy());
    let payload_arg = format!("payload_json={payload}");

    let out = ffmpeg::cmd_hidden("curl.exe")
        .args([
            "-sS",
            "--max-time",
            "120",
            "-w",
            "\n%{http_code}",
            "-F",
            &payload_arg,
            "-F",
            &file_arg,
            &webhook,
        ])
        .output()
        .map_err(|e| format!("Failed to invoke curl.exe for Discord upload: {e}"))?;

    if let Some(tmp) = temp_compressed {
        let _ = std::fs::remove_file(tmp);
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let http_code: u16 = stdout
        .lines()
        .last()
        .and_then(|l| l.trim().parse().ok())
        .unwrap_or(0);
    if !out.status.success() || !(200..300).contains(&http_code) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "Discord upload failed (HTTP {http_code}): {}",
            if !stderr.trim().is_empty() {
                stderr.trim()
            } else {
                stdout.trim()
            }
        ));
    }

    show_toast(
        &app,
        &state,
        ToastPayload {
            kind: "saved".to_string(),
            title: "Uploaded to Discord".to_string(),
            subtitle: source.title.clone(),
            duration_ms: cfg.notifications.duration_ms,
            play_sound: cfg.notifications.play_sound,
            sound_volume: cfg.notifications.sound_volume,
        },
        false,
    );

    Ok("Clip uploaded to Discord channel!".to_string())
}

#[tauri::command]
pub fn inspect_storage(path: String) -> StorageInfo {
    settings::inspect_storage(&path)
}

#[tauri::command]
pub fn get_capture_status(state: State<'_, AppState>) -> CaptureStatus {
    let cfg = state.settings.lock().clone();
    state.capture.lock().status(&cfg)
}

#[tauri::command]
pub fn start_buffer(app: AppHandle, state: State<'_, AppState>) -> Result<CaptureStatus, String> {
    let cfg = state.settings.lock().clone();
    let monitors = windows_util::enumerate_monitors(&app);
    state.capture.lock().start_buffer(&cfg, &monitors)?;
    let st = state.capture.lock().status(&cfg);
    let _ = app.emit("status:updated", &st);
    Ok(st)
}

#[tauri::command]
pub fn stop_buffer(app: AppHandle, state: State<'_, AppState>) -> CaptureStatus {
    let cfg = state.settings.lock().clone();
    state.capture.lock().stop_buffer();
    let st = state.capture.lock().status(&cfg);
    let _ = app.emit("status:updated", &st);
    st
}

#[tauri::command]
pub fn save_clip_now(app: AppHandle) -> Result<ClipEntry, String> {
    perform_save_clip(&app)
}

#[tauri::command]
pub fn toggle_manual_recording(app: AppHandle) -> Result<Option<ClipEntry>, String> {
    perform_toggle_manual(&app)
}

#[tauri::command]
pub fn test_notification(app: AppHandle, state: State<'_, AppState>) {
    let notif = state.settings.lock().notifications.clone();
    let dur = state.settings.lock().capture.duration_seconds;
    show_toast(
        &app,
        &state,
        ToastPayload {
            kind: "saved".to_string(),
            title: "Clip Saved (Preview)".to_string(),
            subtitle: format!("Apex_Legend_Highlight · {}s", dur),
            duration_ms: notif.duration_ms,
            play_sound: notif.play_sound,
            sound_volume: notif.sound_volume,
        },
        true,
    );
}

#[tauri::command]
pub fn list_clips(state: State<'_, AppState>) -> Result<Vec<ClipEntry>, String> {
    state.db.lock().list_all()
}

#[tauri::command]
pub fn scan_clips_folder(state: State<'_, AppState>) -> Result<Vec<ClipEntry>, String> {
    let folder = state.settings.lock().storage.destination_folder.clone();
    let db = state.db.lock();
    db.scan_folder(&folder)?;
    db.list_all()
}

#[tauri::command]
pub fn rename_clip(
    state: State<'_, AppState>,
    id: String,
    new_title: String,
) -> Result<ClipEntry, String> {
    let safe = settings::sanitize_filename(&new_title);
    let db = state.db.lock();
    let Some(mut clip) = db.get_by_id(&id)? else {
        return Err("Clip not found.".to_string());
    };
    let old_path = Path::new(&clip.file_path);
    let parent = old_path.parent().unwrap_or_else(|| Path::new("."));
    let ext = old_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("mp4");
    let mut new_path = parent.join(format!("{safe}.{ext}"));
    if new_path != old_path {
        let mut idx = 2;
        while new_path.exists() {
            new_path = parent.join(format!("{safe}_{idx}.{ext}"));
            idx += 1;
        }
        std::fs::rename(old_path, &new_path)
            .map_err(|e| format!("Failed to rename file: {e}"))?;
    }
    let final_title = new_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(&safe)
        .to_string();
    let final_path = new_path.to_string_lossy().to_string();
    db.rename(&id, &final_title, &final_path)?;
    clip.title = final_title;
    clip.file_path = final_path;
    Ok(clip)
}

#[tauri::command]
pub fn delete_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    let db = state.db.lock();
    if let Some(clip) = db.get_by_id(&id)? {
        let p = Path::new(&clip.file_path);
        if p.exists() {
            trash::delete(p).map_err(|e| format!("Failed to move clip to Recycle Bin: {e}"))?;
        }
        if let Some(thumb) = clip.thumbnail_path {
            let _ = std::fs::remove_file(thumb);
        }
    }
    db.delete_by_id(&id)?;
    drop(db);
    state.auto_clip.remove_clip_from_recent(&id);
    let _ = app.emit("autoclip:updated", ());
    Ok(())
}

#[tauri::command]
pub fn trim_clip(
    app: AppHandle,
    state: State<'_, AppState>,
    req: TrimRequest,
) -> Result<ClipEntry, String> {
    let source = state
        .db
        .lock()
        .get_by_id(&req.clip_id)?
        .ok_or_else(|| "Source clip not found.".to_string())?;

    let cfg = state.settings.lock().clone();
    let encoder = {
        let cap = state.capture.lock();
        ffmpeg::resolve_encoder(&cfg.capture.encoder, &cap.detected_encoders)
    };

    let out_path = ffmpeg::trim_clip(
        Path::new(&source.file_path),
        source.audio_tracks,
        &req,
        &encoder,
    )?;

    let parent_id = if req.save_behavior == SaveBehavior::NewCopy {
        Some(source.id.clone())
    } else {
        source.parent_clip_id.clone()
    };

    let mut new_entry = db::build_clip_entry(
        &out_path,
        source.source_app.clone(),
        parent_id,
        source.trigger_reason.clone(),
    )?;
    new_entry.edited = true;
    if req.save_behavior == SaveBehavior::Overwrite {
        new_entry.id = source.id.clone();
        new_entry.created_at = source.created_at.clone();
        if let Some(old_thumb) = source.thumbnail_path {
            if new_entry.thumbnail_path.as_deref() != Some(old_thumb.as_str()) {
                let _ = std::fs::remove_file(old_thumb);
            }
        }
    }
    state.db.lock().upsert(&new_entry)?;
    let _ = app.emit("clips:updated", &new_entry);

    let dur_s = (new_entry.duration_ms as f64 / 1000.0).round() as u64;
    let out_mb = new_entry.file_size_bytes as f64 / ffmpeg::BYTES_PER_MB;
    show_toast(
        &app,
        &state,
        ToastPayload {
            kind: "saved".to_string(),
            title: if req.save_behavior == SaveBehavior::Overwrite {
                "Clip Updated".to_string()
            } else if req.target_size_mb.is_some() {
                "Compressed Copy Saved".to_string()
            } else {
                "Trimmed Copy Saved".to_string()
            },
            subtitle: if req.target_size_mb.is_some() {
                format!("{} · {}", new_entry.title, ffmpeg::format_mb_display(out_mb))
            } else {
                format!("{} · {}s", new_entry.title, dur_s)
            },
            duration_ms: cfg.notifications.duration_ms,
            play_sound: cfg.notifications.play_sound,
            sound_volume: cfg.notifications.sound_volume,
        },
        false,
    );

    Ok(new_entry)
}

#[tauri::command]
pub fn copy_clip_to_clipboard(path: String) -> Result<(), String> {
    windows_util::copy_file_to_clipboard(&path)
}

#[tauri::command]
pub fn open_in_explorer(path: String) -> Result<(), String> {
    windows_util::open_in_explorer(&path)
}

fn cache_game_icon_from_source(
    app: &AppHandle,
    game_name: &str,
    source_path: &str,
    overwrite: bool,
) -> Option<String> {
    let state = app.state::<AppState>();
    if !overwrite {
        if let Some(existing) = state.db.lock().get_game_icon(game_name) {
            return Some(existing);
        }
    }
    let safe = settings::sanitize_filename(game_name);
    let out_png = settings::game_icons_dir().join(format!("{safe}.png"));
    if windows_util::extract_icon_to_png(source_path, &out_png).is_ok() {
        let path_str = out_png.to_string_lossy().to_string();
        let _ = state.db.lock().set_game_icon(game_name, &path_str);
        let _ = app.emit("icons:updated", ());
        return Some(path_str);
    }
    None
}

#[tauri::command]
pub fn get_game_icons(
    app: AppHandle,
    state: State<'_, AppState>,
) -> std::collections::HashMap<String, String> {
    let (icons, missing) = {
        let db = state.db.lock();
        let current = db.get_all_game_icons();
        let missing_games: Vec<String> = db
            .distinct_games()
            .into_iter()
            .filter(|g| !current.contains_key(g))
            .collect();
        (current, missing_games)
    };

    if !missing.is_empty() {
        let app_c = app.clone();
        std::thread::spawn(move || {
            for game in missing {
                if let Some(src) = windows_util::find_installed_game_icon(&game) {
                    let _ = cache_game_icon_from_source(&app_c, &game, &src, false);
                }
            }
        });
    }

    icons
}

#[tauri::command]
pub fn set_custom_game_icon(
    app: AppHandle,
    game_name: String,
    source_path: String,
) -> Result<String, String> {
    cache_game_icon_from_source(&app, &game_name, &source_path, true)
        .ok_or_else(|| "Failed to extract icon from the selected file.".to_string())
}

#[tauri::command]
pub fn get_auto_clip_status(app: AppHandle, state: State<'_, AppState>) -> AutoClipStatus {
    state.auto_clip.status(&app)
}

#[tauri::command]
pub async fn start_mic_test(app: AppHandle) -> Result<AutoClipStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cfg = state.settings.lock().clone();
        let buffer_running = state.capture.lock().is_buffer_running();
        state.auto_clip.start_mic_test(&cfg, buffer_running)?;
        let status = state.auto_clip.status(&app);
        let _ = app.emit("autoclip:updated", ());
        Ok(status)
    })
    .await
    .map_err(|e| format!("Mic test task failed: {e}"))?
}

#[tauri::command]
pub async fn stop_mic_test(app: AppHandle) -> Result<AutoClipStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.auto_clip.stop_mic_test();
        let status = state.auto_clip.status(&app);
        let _ = app.emit("autoclip:updated", ());
        Ok(status)
    })
    .await
    .map_err(|e| format!("Stop mic test task failed: {e}"))?
}

#[tauri::command]
pub async fn start_voice_command_test(app: AppHandle) -> Result<AutoClipStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let cfg = state.settings.lock().clone();
        let buffer_running = state.capture.lock().is_buffer_running();
        state
            .auto_clip
            .start_voice_command_test(&cfg, buffer_running)?;
        let status = state.auto_clip.status(&app);
        let _ = app.emit("autoclip:updated", ());
        Ok(status)
    })
    .await
    .map_err(|e| format!("Voice test start failed: {e}"))?
}

#[tauri::command]
pub async fn finish_voice_command_test(app: AppHandle) -> Result<VoiceTestResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state.auto_clip.finish_voice_command_test(&app)
    })
    .await
    .map_err(|e| format!("Voice test failed: {e}"))?
}

#[tauri::command]
pub fn cancel_voice_command_test(app: AppHandle, state: State<'_, AppState>) -> AutoClipStatus {
    state.auto_clip.cancel_voice_command_test();
    let status = state.auto_clip.status(&app);
    let _ = app.emit("autoclip:updated", ());
    status
}

#[tauri::command]
pub fn get_model_downloads(
    state: State<'_, AppState>,
) -> std::collections::HashMap<String, ModelDownloadProgress> {
    state.auto_clip.active_downloads_snapshot()
}

/// Starts a background download for a speech/laughter/runtime model and returns immediately.
/// Progress is streamed via `model:download-progress` events and `AutoClipStatus.activeDownloads`,
/// so navigating away from onboarding into Auto-Clip or Settings keeps showing live progress.
#[tauri::command]
pub fn start_model_download(
    app: AppHandle,
    state: State<'_, AppState>,
    model_id: String,
    auto_select: Option<bool>,
) -> Result<(), String> {
    let canonical = match model_id.as_str() {
        "yamnet" | "sherpa-runtime" | "whisper-runtime" => model_id.clone(),
        other => {
            let c = crate::speech::canonical_model_id(other).to_string();
            if !crate::speech::is_valid_model_id(&c) {
                return Err(format!("Unknown AI model id: {other}"));
            }
            c
        }
    };

    if state.auto_clip.is_downloading(&canonical) {
        return Ok(());
    }

    let select_after = auto_select.unwrap_or(false);
    state
        .auto_clip
        .set_download_progress(&app, &canonical, "downloading", 0, 100);

    let app_bg = app.clone();
    std::thread::spawn(move || {
        let state = app_bg.state::<AppState>();
        let res: Result<(), String> = match canonical.as_str() {
            "sherpa-runtime" => crate::speech::ensure_sherpa_runtime_installed_with_progress(
                |stage, dl, tot| {
                    state
                        .auto_clip
                        .set_download_progress(&app_bg, "sherpa-runtime", stage, dl, tot);
                },
            )
            .map(|_| ()),
            "whisper-runtime" => crate::speech::ensure_whisper_runtime_installed_with_progress(
                |stage, dl, tot| {
                    state
                        .auto_clip
                        .set_download_progress(&app_bg, "whisper-runtime", stage, dl, tot);
                },
            )
            .map(|_| ()),
            "yamnet" => {
                match auto_clip::download_yamnet_model_file_with_progress(|dl, tot| {
                    state
                        .auto_clip
                        .set_download_progress(&app_bg, "yamnet", "downloading", dl, tot);
                }) {
                    Ok(_) => {
                        state
                            .auto_clip
                            .set_download_progress(&app_bg, "yamnet", "loading", 100, 100);
                        state.auto_clip.reload_yamnet()
                    }
                    Err(e) => Err(e),
                }
            }
            speech_id => {
                match crate::speech::download_speech_model_with_progress(
                    speech_id,
                    |stage, dl, tot| {
                        state
                            .auto_clip
                            .set_download_progress(&app_bg, speech_id, stage, dl, tot);
                    },
                ) {
                    Ok(_) => {
                        if select_after {
                            state
                                .auto_clip
                                .set_download_progress(&app_bg, speech_id, "loading", 100, 100);
                            {
                                let mut cfg = state.settings.lock();
                                cfg.auto_clip.voice_command_model = speech_id.to_string();
                                let _ = settings::save_settings(&cfg);
                            }
                            state.auto_clip.reload_speech(speech_id)
                        } else {
                            Ok(())
                        }
                    }
                    Err(e) => Err(e),
                }
            }
        };

        if let Err(err) = res {
            state.auto_clip.runtime.lock().speech_error = Some(err);
        }
        state.auto_clip.refresh_installed_cache();
        state.auto_clip.clear_download_progress(&app_bg, &canonical);
        let _ = app_bg.emit("autoclip:updated", ());
    });

    Ok(())
}

#[tauri::command]
pub async fn download_yamnet_model(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        state
            .auto_clip
            .set_download_progress(&app, "yamnet", "downloading", 0, 16_061_896);
        let path_res = auto_clip::download_yamnet_model_file_with_progress(|dl, tot| {
            state
                .auto_clip
                .set_download_progress(&app, "yamnet", "downloading", dl, tot);
        });
        let path = match path_res {
            Ok(p) => p,
            Err(e) => {
                state.auto_clip.clear_download_progress(&app, "yamnet");
                return Err(e);
            }
        };
        state
            .auto_clip
            .set_download_progress(&app, "yamnet", "loading", 100, 100);
        let reload_res = state.auto_clip.reload_yamnet();
        state.auto_clip.refresh_installed_cache();
        state.auto_clip.clear_download_progress(&app, "yamnet");
        reload_res?;
        let _ = app.emit("autoclip:updated", ());
        Ok(path)
    })
    .await
    .map_err(|e| format!("YAMNet download task failed: {e}"))?
}

#[tauri::command]
pub async fn download_speech_model(
    app: AppHandle,
    model_id: Option<String>,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let target_model = model_id
            .map(|s| crate::speech::canonical_model_id(&s).to_string())
            .filter(|s| crate::speech::is_valid_model_id(s))
            .unwrap_or_else(|| state.settings.lock().auto_clip.voice_command_model.clone());
        state
            .auto_clip
            .set_download_progress(&app, &target_model, "downloading", 0, 100);
        let dl_res =
            crate::speech::download_speech_model_with_progress(&target_model, |stage, dl, tot| {
                state
                    .auto_clip
                    .set_download_progress(&app, &target_model, stage, dl, tot);
            });
        let path = match dl_res {
            Ok(p) => p,
            Err(e) => {
                state.auto_clip.clear_download_progress(&app, &target_model);
                return Err(e);
            }
        };
        state
            .auto_clip
            .set_download_progress(&app, &target_model, "loading", 100, 100);
        {
            let mut cfg = state.settings.lock();
            cfg.auto_clip.voice_command_model = target_model.clone();
            let _ = settings::save_settings(&cfg);
        }
        let reload_res = state.auto_clip.reload_speech(&target_model);
        state.auto_clip.refresh_installed_cache();
        state.auto_clip.clear_download_progress(&app, &target_model);
        reload_res?;
        let _ = app.emit("autoclip:updated", ());
        Ok(path)
    })
    .await
    .map_err(|e| format!("Speech model download task failed: {e}"))?
}

fn collect_ai_models_sync(state: &AppState) -> Vec<AiModelInfo> {
    state.auto_clip.refresh_installed_cache();
    let active_speech_id = state.settings.lock().auto_clip.voice_command_model.clone();
    let loaded_speech_id = state.auto_clip.loaded_speech_model_id();
    let loaded_runtime = loaded_speech_id
        .as_deref()
        .and_then(crate::speech::find_model_spec)
        .map(|s| s.runtime);
    let yamnet_loaded = state.auto_clip.is_yamnet_loaded();

    let sherpa_exe = crate::speech::find_sherpa_server_exe();
    let sherpa_dir = settings::sherpa_bin_dir();
    let sherpa_installed = sherpa_exe.is_some();

    let whisper_exe = crate::speech::find_whisper_server_exe();
    let whisper_dir = settings::whisper_bin_dir();
    let whisper_installed = whisper_exe.is_some();

    let yamnet_path = settings::yamnet_model_path();

    let mut list = Vec::new();

    // Place speech models first with Moonshine Base at the very top, followed by Whisper Small (both Recommended)
    for spec in crate::speech::SPEECH_MODELS {
        let disk_path = crate::speech::model_disk_path(spec.id);
        let weights_present = crate::speech::are_model_files_present(spec.id);
        let runtime_badge = match spec.runtime {
            crate::speech::SpeechRuntimeKind::SherpaOnnx => "Sherpa-ONNX",
            crate::speech::SpeechRuntimeKind::WhisperCpp => "Whisper.cpp",
        };
        list.push(AiModelInfo {
            id: spec.id.to_string(),
            name: spec.name.to_string(),
            kind: "speech".to_string(),
            language_badge: Some(spec.language_badge.to_string()),
            runtime_badge: Some(runtime_badge.to_string()),
            recommended: spec.recommended,
            description: spec.description.to_string(),
            expected_size_label: spec.expected_size_label.to_string(),
            installed: weights_present,
            loaded: loaded_speech_id.as_deref() == Some(spec.id),
            active: active_speech_id == spec.id,
            size_bytes: if weights_present {
                crate::speech::dir_size_bytes(&disk_path)
            } else {
                0
            },
            file_path: disk_path.to_string_lossy().to_string(),
        });
    }

    list.push(AiModelInfo {
        id: "yamnet".to_string(),
        name: "YAMNet Laughter & Cheering AI (BETA)".to_string(),
        kind: "laughter".to_string(),
        language_badge: None,
        runtime_badge: Some("ONNX".to_string()),
        recommended: false,
        description: "Offline sound classifier for laughter, giggles, and cheering reactions."
            .to_string(),
        expected_size_label: "~15 MB".to_string(),
        installed: yamnet_path.exists(),
        loaded: yamnet_loaded,
        active: yamnet_loaded,
        size_bytes: crate::speech::dir_size_bytes(&yamnet_path),
        file_path: yamnet_path.to_string_lossy().to_string(),
    });

    list.push(AiModelInfo {
        id: "sherpa-runtime".to_string(),
        name: "Sherpa-ONNX Fast ASR Runtime".to_string(),
        kind: "runtime".to_string(),
        language_badge: Some("TR / EN".to_string()),
        runtime_badge: Some("Runtime".to_string()),
        recommended: false,
        description:
            "Ultra-fast local ONNX ASR server powering Moonshine voice command models."
                .to_string(),
        expected_size_label: "~31 MB".to_string(),
        installed: sherpa_installed,
        loaded: loaded_runtime == Some(crate::speech::SpeechRuntimeKind::SherpaOnnx),
        active: sherpa_installed,
        size_bytes: if sherpa_installed {
            crate::speech::dir_size_bytes(&sherpa_dir)
        } else {
            0
        },
        file_path: sherpa_exe
            .unwrap_or(sherpa_dir)
            .to_string_lossy()
            .to_string(),
    });

    list.push(AiModelInfo {
        id: "whisper-runtime".to_string(),
        name: "Whisper.cpp Fast Runtime".to_string(),
        kind: "runtime".to_string(),
        language_badge: Some("TR / EN".to_string()),
        runtime_badge: Some("Runtime".to_string()),
        recommended: false,
        description:
            "Local whisper-server.exe with short-window (-ac 384) greedy decoding for Whisper models."
                .to_string(),
        expected_size_label: "~9 MB".to_string(),
        installed: whisper_installed,
        loaded: loaded_runtime == Some(crate::speech::SpeechRuntimeKind::WhisperCpp),
        active: whisper_installed,
        size_bytes: if whisper_installed {
            crate::speech::dir_size_bytes(&whisper_dir)
        } else {
            0
        },
        file_path: whisper_exe
            .unwrap_or(whisper_dir)
            .to_string_lossy()
            .to_string(),
    });

    // Surface legacy/deprecated models if still present on disk so user can delete them cleanly
    let legacy_turbo = settings::whisper_model_path("large-v3-turbo");
    if legacy_turbo.exists() {
        list.push(AiModelInfo {
            id: "legacy-large-v3-turbo".to_string(),
            name: "Legacy Whisper Large-v3 Turbo (Slow)".to_string(),
            kind: "legacy".to_string(),
            language_badge: Some("TR / EN".to_string()),
            runtime_badge: Some("Legacy".to_string()),
            recommended: false,
            description: "Heavy 547 MB model replaced by faster Turkish & English models. Safe to delete."
                .to_string(),
            expected_size_label: "~547 MB".to_string(),
            installed: true,
            loaded: false,
            active: false,
            size_bytes: crate::speech::dir_size_bytes(&legacy_turbo),
            file_path: legacy_turbo.to_string_lossy().to_string(),
        });
    }

    let legacy_path = settings::models_dir().join("speech_ctc.onnx");
    if legacy_path.exists() {
        list.push(AiModelInfo {
            id: "legacy-quartznet".to_string(),
            name: "Legacy QuartzNet (Unused English-Only)".to_string(),
            kind: "legacy".to_string(),
            language_badge: Some("English".to_string()),
            runtime_badge: Some("Legacy".to_string()),
            recommended: false,
            description: "Old English-only speech model. Safe to delete.".to_string(),
            expected_size_label: "~72 MB".to_string(),
            installed: true,
            loaded: false,
            active: false,
            size_bytes: crate::speech::dir_size_bytes(&legacy_path),
            file_path: legacy_path.to_string_lossy().to_string(),
        });
    }

    list
}

#[tauri::command]
pub async fn list_ai_models(app: AppHandle) -> Result<Vec<AiModelInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        Ok(collect_ai_models_sync(&state))
    })
    .await
    .map_err(|e| format!("List AI models failed: {e}"))?
}

#[tauri::command]
pub async fn install_ai_model(
    app: AppHandle,
    model_id: String,
) -> Result<Vec<AiModelInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let key = match model_id.as_str() {
            "sherpa-runtime" | "whisper-runtime" | "yamnet" => model_id.clone(),
            other => crate::speech::canonical_model_id(other).to_string(),
        };
        state
            .auto_clip
            .set_download_progress(&app, &key, "downloading", 0, 100);
        let res: Result<(), String> = match key.as_str() {
            "sherpa-runtime" => crate::speech::ensure_sherpa_runtime_installed_with_progress(
                |stage, dl, tot| {
                    state
                        .auto_clip
                        .set_download_progress(&app, "sherpa-runtime", stage, dl, tot);
                },
            )
            .map(|_| ()),
            "whisper-runtime" => crate::speech::ensure_whisper_runtime_installed_with_progress(
                |stage, dl, tot| {
                    state
                        .auto_clip
                        .set_download_progress(&app, "whisper-runtime", stage, dl, tot);
                },
            )
            .map(|_| ()),
            "yamnet" => match auto_clip::download_yamnet_model_file_with_progress(|dl, tot| {
                state
                    .auto_clip
                    .set_download_progress(&app, "yamnet", "downloading", dl, tot);
            }) {
                Ok(_) => {
                    state
                        .auto_clip
                        .set_download_progress(&app, "yamnet", "loading", 100, 100);
                    state.auto_clip.reload_yamnet()
                }
                Err(e) => Err(e),
            },
            canonical => {
                if !crate::speech::is_valid_model_id(canonical) {
                    Err(format!("Unknown AI model id: {model_id}"))
                } else {
                    match crate::speech::download_speech_model_with_progress(
                        canonical,
                        |stage, dl, tot| {
                            state
                                .auto_clip
                                .set_download_progress(&app, canonical, stage, dl, tot);
                        },
                    ) {
                        Ok(_) => {
                            state
                                .auto_clip
                                .set_download_progress(&app, canonical, "loading", 100, 100);
                            {
                                let mut cfg = state.settings.lock();
                                cfg.auto_clip.voice_command_model = canonical.to_string();
                                let _ = settings::save_settings(&cfg);
                            }
                            state.auto_clip.reload_speech(canonical)
                        }
                        Err(e) => Err(e),
                    }
                }
            }
        };
        state.auto_clip.clear_download_progress(&app, &key);
        res?;
        let models = collect_ai_models_sync(&state);
        let _ = app.emit("autoclip:updated", ());
        Ok(models)
    })
    .await
    .map_err(|e| format!("Install AI model task failed: {e}"))?
}

#[tauri::command]
pub async fn load_ai_model(app: AppHandle, model_id: String) -> Result<Vec<AiModelInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match model_id.as_str() {
            "yamnet" => {
                state.auto_clip.reload_yamnet()?;
            }
            other => {
                let canonical = crate::speech::canonical_model_id(other).to_string();
                if !crate::speech::is_valid_model_id(&canonical) {
                    return Err(format!("Cannot load model '{other}' directly."));
                }
                crate::speech::ensure_runtime_for_model(&canonical)?;
                {
                    let mut cfg = state.settings.lock();
                    cfg.auto_clip.voice_command_model = canonical.clone();
                    let _ = settings::save_settings(&cfg);
                }
                state.auto_clip.reload_speech(&canonical)?;
            }
        }
        let models = collect_ai_models_sync(&state);
        let _ = app.emit("autoclip:updated", ());
        Ok(models)
    })
    .await
    .map_err(|e| format!("Load AI model task failed: {e}"))?
}

#[tauri::command]
pub async fn unload_ai_model(
    app: AppHandle,
    model_id: String,
) -> Result<Vec<AiModelInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match model_id.as_str() {
            "yamnet" => {
                state.auto_clip.unload_yamnet();
            }
            "sherpa-runtime" | "whisper-runtime" => {
                state.auto_clip.unload_speech();
            }
            other => {
                let canonical = crate::speech::canonical_model_id(other);
                if !crate::speech::is_valid_model_id(canonical) {
                    return Err(format!("Unknown AI model id: {other}"));
                }
                state.auto_clip.unload_speech();
            }
        }
        let models = collect_ai_models_sync(&state);
        let _ = app.emit("autoclip:updated", ());
        Ok(models)
    })
    .await
    .map_err(|e| format!("Unload AI model task failed: {e}"))?
}

#[tauri::command]
pub async fn delete_ai_model(
    app: AppHandle,
    model_id: String,
) -> Result<Vec<AiModelInfo>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        match model_id.as_str() {
            "sherpa-runtime" => {
                state.auto_clip.unload_speech();
                std::thread::sleep(Duration::from_millis(120));
                crate::speech::delete_sherpa_runtime()?;
            }
            "whisper-runtime" => {
                state.auto_clip.unload_speech();
                std::thread::sleep(Duration::from_millis(120));
                crate::speech::delete_whisper_runtime()?;
            }
            "yamnet" => {
                state.auto_clip.unload_yamnet();
                let p = settings::yamnet_model_path();
                if p.exists() {
                    std::fs::remove_file(&p)
                        .map_err(|e| format!("Failed to delete YAMNet model: {e}"))?;
                }
                {
                    let mut cfg = state.settings.lock();
                    cfg.auto_clip.mic_laughter_enabled = false;
                    let _ = settings::save_settings(&cfg);
                }
            }
            "legacy-large-v3-turbo" => {
                let p = settings::whisper_model_path("large-v3-turbo");
                if p.exists() {
                    std::fs::remove_file(&p)
                        .map_err(|e| format!("Failed to delete legacy Whisper Large model: {e}"))?;
                }
            }
            "legacy-quartznet" => {
                let p = settings::models_dir().join("speech_ctc.onnx");
                if p.exists() {
                    std::fs::remove_file(&p)
                        .map_err(|e| format!("Failed to delete legacy QuartzNet model: {e}"))?;
                }
            }
            other => {
                let canonical = crate::speech::canonical_model_id(other);
                if !crate::speech::is_valid_model_id(canonical) {
                    return Err(format!("Unknown AI model id: {other}"));
                }
                if state.auto_clip.loaded_speech_model_id().as_deref() == Some(canonical) {
                    state.auto_clip.unload_speech();
                    std::thread::sleep(Duration::from_millis(120));
                }
                crate::speech::delete_speech_model(canonical)?;
            }
        }
        let models = collect_ai_models_sync(&state);
        let _ = app.emit("autoclip:updated", ());
        Ok(models)
    })
    .await
    .map_err(|e| format!("Delete AI model task failed: {e}"))?
}

#[tauri::command]
pub fn simulate_auto_trigger(
    app: AppHandle,
    state: State<'_, AppState>,
    label: String,
) -> Result<(), String> {
    let game = windows_util::active_window_title().unwrap_or_else(|| "Desktop".to_string());
    state.auto_clip.trigger_event(
        &app,
        game,
        label,
        "Manual test trigger from Auto-Clip panel".to_string(),
        true,
        None,
    )
}

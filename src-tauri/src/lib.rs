mod audio;
mod auto_clip;
mod capture;
mod commands;
mod db;
mod ffmpeg;
mod models;
mod settings;
mod speech;
mod windows_util;

use auto_clip::AutoClipEngine;
use capture::CaptureManager;
use commands::AppState;
use db::ClipDb;
use parking_lot::Mutex;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, WindowEvent};

pub fn run() {
    let loaded_settings = settings::load_settings();
    let detected_encoders = ffmpeg::detect_encoders();
    let ddagrab_ok = ffmpeg::ddagrab_available();
    let db = ClipDb::open().expect("Failed to initialize SQLite database");

    let state = AppState {
        settings: Mutex::new(loaded_settings.clone()),
        capture: Mutex::new(CaptureManager::new(detected_encoders, ddagrab_ok)),
        db: Mutex::new(db),
        auto_clip: AutoClipEngine::new(loaded_settings.auto_clip.voice_command_model.clone()),
        last_save_at: Mutex::new(None),
        toast_seq: AtomicU64::new(0),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(state)
        .setup(|app| {
            let handle = app.handle().clone();
            let st = handle.state::<AppState>();
            let cfg = st.settings.lock().clone();

            // Show main window immediately unless launched at Windows boot with --tray
            let launch_in_tray = std::env::args().any(|a| a == "--tray");
            if !launch_in_tray {
                if let Some(main_win) = handle.get_webview_window("main") {
                    let _ = main_win.show();
                    let _ = main_win.set_focus();
                }
            }

            // Scan destination folder asynchronously so PeakFrame's window opens instantaneously!
            let scan_handle = handle.clone();
            let scan_folder = cfg.storage.destination_folder.clone();
            std::thread::spawn(move || {
                let added = {
                    let st = scan_handle.state::<AppState>();
                    let count = st.db.lock().scan_folder(&scan_folder).unwrap_or(0);
                    count
                };
                if added > 0 {
                    let _ = scan_handle.emit("clips:updated", ());
                }
            });

            // Configure toast window styles (non-activating, click-through, topmost)
            if let Some(toast_win) = handle.get_webview_window("toast") {
                windows_util::apply_toast_window_styles(&toast_win);
                let _ = toast_win.hide();
            }

            // Register global hotkeys (Save Clip, Toggle Manual Recording, Add Bookmark)
            if let Err(err) = commands::register_hotkeys(&handle, &cfg) {
                eprintln!("Hotkey warning: {err}");
            }

            // Auto-start replay buffer if enabled
            if cfg.capture.auto_start_buffer {
                let monitors = windows_util::enumerate_monitors(&handle);
                if let Err(err) = st.capture.lock().start_buffer(&cfg, &monitors) {
                    st.capture.lock().last_error = Some(err);
                }
            }

            // Start Smart Auto-Clip workers (Mic AI, Offline Voice Command AI)
            st.auto_clip.start_workers(handle.clone());

            // Start Sleep/Wake Buffer Auto-Recovery watchdog (every 5s)
            let watch_handle = handle.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(5));
                let st = watch_handle.state::<AppState>();
                let cfg = st.settings.lock().clone();
                let monitors = windows_util::enumerate_monitors(&watch_handle);
                let recovered = st.capture.lock().check_and_recover_buffer(&cfg, &monitors);
                if recovered {
                    let _ = watch_handle.emit("status:updated", ());
                }
            });

            // Start XInput Controller / Gamepad Combo listener (zero work when disabled)
            let gp_handle = handle.clone();
            std::thread::spawn(move || {
                let mut held_since: Option<Instant> = None;
                let mut last_fired = Instant::now() - Duration::from_secs(5);
                loop {
                    let (enabled, combo) = {
                        let st = gp_handle.state::<AppState>();
                        let cap = &st.settings.lock().capture;
                        (cap.gamepad_combo_enabled, cap.gamepad_combo.clone())
                    };
                    if !enabled {
                        held_since = None;
                        std::thread::sleep(Duration::from_millis(400));
                        continue;
                    }
                    if windows_util::is_gamepad_combo_pressed(&combo) {
                        let start = *held_since.get_or_insert_with(Instant::now);
                        if start.elapsed() >= Duration::from_millis(140)
                            && last_fired.elapsed() >= Duration::from_secs(2)
                        {
                            last_fired = Instant::now();
                            held_since = None;
                            let h = gp_handle.clone();
                            std::thread::spawn(move || {
                                let _ = commands::perform_save_clip(&h);
                            });
                        }
                    } else {
                        held_since = None;
                    }
                    std::thread::sleep(Duration::from_millis(55));
                }
            });

            // Build system tray menu
            let open_i = MenuItem::with_id(&handle, "open", "Open PeakFrame", true, None::<&str>)?;
            let sep1 = PredefinedMenuItem::separator(&handle)?;
            let save_i =
                MenuItem::with_id(&handle, "save", "Save Replay Clip", true, None::<&str>)?;
            let rec_i = MenuItem::with_id(
                &handle,
                "rec",
                "Start / Stop Recording",
                true,
                None::<&str>,
            )?;
            let bm_i = MenuItem::with_id(
                &handle,
                "bookmark",
                "Add Highlight Bookmark",
                true,
                None::<&str>,
            )?;
            let pause_i = MenuItem::with_id(
                &handle,
                "pause",
                "Pause / Resume Buffer",
                true,
                None::<&str>,
            )?;
            let sep2 = PredefinedMenuItem::separator(&handle)?;
            let quit_i = MenuItem::with_id(&handle, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(
                &handle,
                &[&open_i, &sep1, &save_i, &rec_i, &bm_i, &pause_i, &sep2, &quit_i],
            )?;

            let mut tray = TrayIconBuilder::with_id("main-tray")
                .menu(&menu)
                .tooltip("PeakFrame")
                .on_menu_event(|app_h, ev| match ev.id().as_ref() {
                    "open" => {
                        if let Some(w) = app_h.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.unminimize();
                            let _ = w.set_focus();
                        }
                    }
                    "save" => {
                        let a = app_h.clone();
                        std::thread::spawn(move || {
                            let _ = commands::perform_save_clip(&a);
                        });
                    }
                    "rec" => {
                        let a = app_h.clone();
                        std::thread::spawn(move || {
                            let _ = commands::perform_toggle_manual(&a);
                        });
                    }
                    "bookmark" => {
                        let a = app_h.clone();
                        std::thread::spawn(move || {
                            let _ = commands::perform_add_bookmark(&a);
                        });
                    }
                    "pause" => {
                        let a = app_h.clone();
                        std::thread::spawn(move || {
                            let st = a.state::<AppState>();
                            let cfg = st.settings.lock().clone();
                            let mons = windows_util::enumerate_monitors(&a);
                            let _ = st.capture.lock().toggle_pause(&cfg, &mons);
                        });
                    }
                    "quit" => {
                        let st = app_h.state::<AppState>();
                        st.auto_clip.shutdown();
                        st.capture.lock().shutdown();
                        app_h.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray_h, ev| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = ev
                    {
                        if let Some(w) = tray_h.app_handle().get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.unminimize();
                            let _ = w.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let _ = tray.build(app)?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::update_settings,
            commands::get_system_capabilities,
            commands::install_ffmpeg,
            commands::get_running_apps,
            commands::inspect_storage,
            commands::get_capture_status,
            commands::start_buffer,
            commands::stop_buffer,
            commands::save_clip_now,
            commands::toggle_manual_recording,
            commands::add_manual_bookmark,
            commands::test_notification,
            commands::list_clips,
            commands::scan_clips_folder,
            commands::rename_clip,
            commands::delete_clip,
            commands::trim_clip,
            commands::get_clip_audio_tracks,
            commands::get_clip_waveform,
            commands::extract_audio_track_preview,
            commands::compress_clip_for_discord,
            commands::upload_clip_to_discord,
            commands::copy_clip_to_clipboard,
            commands::start_native_drag,
            commands::open_in_explorer,
            commands::get_game_icons,
            commands::set_custom_game_icon,
            commands::get_auto_clip_status,
            commands::start_mic_test,
            commands::stop_mic_test,
            commands::start_voice_command_test,
            commands::finish_voice_command_test,
            commands::cancel_voice_command_test,
            commands::get_model_downloads,
            commands::start_model_download,
            commands::download_yamnet_model,
            commands::download_speech_model,
            commands::list_ai_models,
            commands::install_ai_model,
            commands::load_ai_model,
            commands::unload_ai_model,
            commands::delete_ai_model,
            commands::simulate_auto_trigger,
        ])
        .run(tauri::generate_context!())
        .expect("error while running PeakFrame");
}

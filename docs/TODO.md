# PeakFrame — To-Do List

> **Last Updated:** 2026-12-28  
> **Status Legend:** `[ ]` Not started · `[~]` In progress · `[x]` Done  
> Core decisions are finalized in [DESIGN.md](./DESIGN.md) and documented for users in [USER_GUIDE.md](./USER_GUIDE.md).

---

## Phase 0: Discovery, Design & Environment Setup
- [x] Inspect workspace and confirm clean starting state
- [x] Draft initial Design Document ([DESIGN.md](./DESIGN.md))
- [x] Draft initial To-Do List ([TODO.md](./TODO.md))
- [x] Draft initial Roadmap & Progress tracker ([ROADMAP.md](./ROADMAP.md))
- [x] Confirm target platform & tech stack (Windows-only, Tauri v2 + Rust + React/TypeScript)
- [x] Confirm capture mode (Both: rolling replay buffer + manual start/stop)
- [x] Confirm audio track strategy (Configurable in settings; default: separate game + mic tracks)
- [x] Confirm notification style (Non-focus-stealing 4-corner toast + monitor choice + optional chime)
- [x] Confirm sharing targets (Copy file to clipboard, Open in Explorer, native OLE drag-and-drop, Discord export)
- [x] Confirm trim editor scope & default save behavior (Simple & fast, lossless + accurate, save as new copy)
- [x] Finalize Design Document & implemented layout
- [x] Audit local dev environment (FFmpeg `N-127043`, FFprobe, WebView2 `159.0.4402.55` ready)
- [x] Install Tauri v2 prerequisites (Node.js LTS, Rust toolchain, MSVC Build Tools + Windows SDK)
- [x] Initialize Tauri v2 + React/TypeScript project scaffold & generate app icons
- [x] Confirm final app name & branding (**PeakFrame** — renamed across app, configs, tray & docs with automatic legacy data migration)

## Phase 1: Technical Spike & Core Capture Engine (MVP)
- [x] Scaffold Tauri v2 project (Rust backend + React/TypeScript frontend, build & test scripts)
- [x] Implement FFmpeg capability check & parallel hardware encoder probe (`h264_nvenc`, `h264_amf`, `h264_qsv`, `libx264`)
- [x] Implement Windows screen capture pipeline (`ddagrab` DXGI primary with automatic `gdigrab` fallback + optional HDR-to-SDR Hable tone mapping)
- [x] Implement WASAPI audio capture supporting selectable modes:
  - [x] System + Mic on separate tracks *(default 3-track MP4)*
  - [x] System + Mic mixed single track
  - [x] System / game audio only
  - [x] True per-application process loopback capture (native Windows 10/11 `ActivateAudioInterfaceAsync` + `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE` with running-app selector & automatic foreground targeting)
- [x] Build decoupled in-memory RAM GOP replay buffer (`VideoRamRing`) + wall-clock silence-padded RAM audio rings (`AudioRamRing` with `timeBeginPeriod(1)`)
- [x] Vendor-neutral GPU pipeline (`ddagrab` zero-copy D3D11 for NVIDIA NVENC & AMD AMF with `-bf 0 -forced-idr 1`, automatic `hwdownload` fallback for Intel QSV / scaled / CPU x264, `gdigrab` final fallback)
- [x] Add live capture telemetry (real FPS, dropped frames, buffered seconds, RAM MB)
- [x] Build manual start/stop recording mode with highlight bookmarks (`Alt+F8` / UI button)
- [x] Register global hotkeys (`Alt+F10` save clip, `Alt+F9` toggle recording, `Alt+F8` bookmark) + XInput controller/gamepad combo (`LB+RB+Back` etc.)
- [x] Write saved clips reliably to disk (`-movflags +faststart`)
- [x] Benchmark zero-copy NVENC & hwdownload capture throughput (verified 60.0 FPS, 0 dropped, 1.00x speed)

## Phase 2: Destination Folder, Settings & Notifications
- [x] Create persistent settings storage (`settings.json` with normalization/clamping & unit tests)
- [x] Build Settings UI:
  - [x] Global hotkey recorder/rebinder + XInput gamepad combo settings
  - [x] Clip duration selector (`15s`–`300s` + custom), HDR-to-SDR, auto-start with Windows
  - [x] Monitor (with DPI readout), resolution, FPS, bitrate, and detected encoder selectors
  - [x] Audio mode selector (incl. Per-App running window picker), device pickers, gain sliders, & mic mute toggle
  - [x] Destination folder picker with free-space check, writable-path validation, & optional Discord Webhook URL
  - [x] Filename template with token chips, live preview, & optional subfolder-by-game toggle
- [x] Build dedicated non-activating, click-through Tauri notification toast window (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW`) with mixed-DPI target-monitor scaling, 4-corner selector, & optional chime
- [x] Add system tray icon with quick actions (Open App, Save Replay Clip, Start/Stop Recording, Add Bookmark, Pause/Resume Buffer, Quit)

## Phase 3: Clip Library, Trim Editor & Save Flow
- [x] Set up bundled local SQLite clip index (with `trigger_reason` & `bookmarks_json`) + FFmpeg thumbnail generator
- [x] Asynchronous startup folder scanner & missing-file cleanup
- [x] Build Clip Library view (compact game folder pills + universal icons, search, sort, track/res/fps/bookmark badges)
- [x] Add clip actions: Play/Trim, Rename inline, Copy File, Native OLE Drag-Out, Open in Explorer, Delete (to Recycle Bin)
- [x] Build dedicated full-page Clip Playback & Trim View (`ClipPlayerView.tsx`):
  - [x] Custom video controls, inline title rename, game icon + metadata, & clickable gold bookmark pins
  - [x] Inline Trim drawer with live **audio waveform preview**, draggable In/Out handles, Loop toggle, & Options popover
  - [x] Fast lossless trim & frame-accurate re-encode, **9:16 vertical crop** (with live preview guide), **burn-in text captions** (Top/Center/Bottom with live preview), & mic track exclusion
  - [x] Save as New Copy *(default)* with editable filename + Overwrite Original option

## Phase 4: Sharing & Export
- [x] Implement Windows "Copy File to Clipboard" (`CF_HDROP`) for instant `Ctrl+V` into Discord/Slack/Explorer
- [x] Implement "Open in Explorer" (`/select` highlights exact file)
- [x] Upgrade drag-and-drop to native Windows OLE file drop (`SHCreateDataObject` + `DoDragDrop` `CF_HDROP`) for direct drop into Discord/Explorer
- [x] Add size-target compression presets (`< 10 MB` Discord Free / `< 25 MB` Discord Nitro) & optional direct **Discord Webhook upload** (auto-compresses > 10 MB clips)

## Phase 4.5: Smart Auto-Clip Engine, Turkish/English Whisper Voice AI & Supported Games
- [x] Fix "Overwrite Original" trim reload bug (handle release + Windows rename retry + cache-busted asset URLs + orphan thumbnail cleanup)
- [x] Add `AutoClipSettings` & SQLite `trigger_reason` migration
- [x] Implement automatic live mic testing on the Auto-Clip page (removed manual Test Mic button; live dB meter, Top-3 YAMNet sounds, and Whisper transcript run automatically while viewing Auto-Clip)
- [x] Mark **AI Laughter & Cheering** with **`BETA`** badge and raise default confidence threshold to `55%`
- [x] Replace English-only QuartzNet with **OpenAI Whisper (`whisper.cpp` persistent local server)** supporting **Turkish, English & Auto-Detect**, selectable **`Large-v3 Turbo Q5` (~574 MB)** & **`Small Q5` (~190 MB)** models, wake-phrase `initial_prompt` hinting, & Turkish/English wake-word matching
- [x] Clean up Supported Games UI for **Rocket League** (concise description, removed manual username input, added **`Only my goals`** toggle backed by upscaled top-right personal medal OCR + automatic silent `Launch.log` handle detection) + Free Play Goals, Epic Save, & Overtime
- [x] Upgrade Auto-Clip "Captured This Session" to visual 16:9 thumbnail cards synced with deletions

## Phase 5: Polish, QA & Packaging
- [x] Enforce single-instance behavior (`tauri-plugin-single-instance`)
- [x] Multi-monitor mixed-DPI hardening (target-monitor DPI toast sizing & positioning + DPI readout in Settings)
- [x] Low-disk-space warning (< 2 GB) & pre-save guard (< 250 MB), missing destination folder auto-recovery, and sleep/wake replay buffer auto-recovery watchdog
- [x] Startup time & memory optimization (parallel 4-encoder probing, async startup folder scan, bounded RAM ring caps)
- [x] Add **Start PeakFrame with Windows** toggle (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`)
- [x] Frontend TypeScript type-check & Vite production build (`npm.cmd run build`)
- [x] Rust backend unit tests (`cargo test`)
- [x] Create NSIS/MSI installer bundle (`npx.cmd tauri build`) & release user guide ([USER_GUIDE.md](./USER_GUIDE.md))
- [ ] Optional live in-game QA pass with Rocket League (user live gameplay verification of v1.0 Whisper Turkish commands, Only My Goals, & Per-App audio)

# PeakFrame — Design Document

> **Status:** v1.7 (`PeakFrame v0.7.0` — Single-Instance Window Focus, NeMo-Exact Offline Voice AI + Live In-App Mic & Voice Test, Rocket League Player-Only Goal Detection)  
> **Last Updated:** 2026-12-28  
> **Companion Docs:** [TODO.md](./TODO.md) · [ROADMAP.md](./ROADMAP.md)

---

## 1. Overview & Vision

**PeakFrame** *(formerly working title: Project Game Clip)* is a lightweight desktop application for capturing, watching, trimming, saving, and sharing gameplay highlights with minimal performance impact during play.

The core experience prioritizes **zero-friction capture**: press a hotkey right after a great moment, get an unobtrusive confirmation notification in your preferred corner of the screen, and later open the library to trim, save, and share the clip in seconds.

### Core Requirements (Confirmed)
- **Hotkey Capture:** Instant clip capture triggered via a customizable global hotkey.
- **Destination Folder:** User-selectable directory for saved clips (plus clear organization).
- **Capture Notifications:** Visual confirmation when a clip is captured, with configurable screen corner positioning (e.g., top-right, top-left, bottom-right, bottom-left).
- **Configurable Clip Duration:** Choose how long captured clips should be.
- **Trim, Save & Share:** Built-in clip trimming, saving, and sharing workflow.

---

## 2. Goals & Non-Goals

### Goals
- Minimal CPU/GPU/RAM footprint while a game is running.
- Reliable capture across borderless windowed and fullscreen games.
- Hardware-accelerated video encoding where available (NVENC, AMF, Intel QuickSync) with software fallback (x264).
- Fast, intuitive clip trimming (quick export without needing an external video editor).
- Clean settings UX — sensible defaults out of the box, deeper controls when needed.

### Non-Goals (Initial v1 Scope)
- Live streaming to Twitch/YouTube.
- Full multi-track non-linear video editor (transitions, keyframe VFX, captions, vertical crop).
- Cloud hosting, social feeds, or direct third-party uploads (Discord webhook, YouTube, S3/R2 — kept in post-v1 backlog).
- True DLL-injected in-game overlay (non-activating corner toast is v1; anti-cheat safe by design).
- Mobile companion app.

---

## 3. Target Platform & Architecture (Confirmed)

**Target Platform:** Windows 10/11 (64-bit) desktop application built with **Tauri**.

### Technology Stack
- **App Shell & Backend:** Tauri v2 + Rust (system tray, global hotkeys, Windows capture & encoding orchestration, SQLite index, file operations, clipboard copy, notification window management).
- **Frontend UI:** React + TypeScript (library grid, settings panels, fast trim editor, notification toast view).
- **Capture Pipeline:** Windows Graphics Capture (WGC) API (primary) with DXGI Desktop Duplication fallback.
- **Audio Pipeline:** WASAPI Loopback (system/game audio) + WASAPI Capture (microphone), with optional per-application audio loopback (Windows 10 2004+ process loopback API) selectable in settings.
- **Encoding & Media Processing:** FFmpeg / libav (bundled sidecar or linked) with hardware encoder auto-detection (`h264_nvenc`, `h264_amf`, `h264_qsv`) and software fallback (`libx264`).
- **Notification Layer:** Dedicated lightweight Tauri transparent/borderless window configured with non-activating, click-through, topmost Windows styles (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST`).
- **Local Storage:** JSON config (`settings.json`) + SQLite index (clips, thumbnails, metadata).

```mermaid
flowchart LR
    hotkey["Global Hotkey Listener"] --> engine["Capture & Replay Engine"]
    game["Game Window / Display (WGC / DXGI)"] --> engine
    audio["Audio Sources (WASAPI)"] --> engine
    engine --> enc["Hardware Encoder (NVENC / AMF / QSV)"]
    enc --> buf["Rolling Replay Buffer (RAM / Temp Disk)"]
    buf -->|Save Trigger| writer["Clip Writer (MP4/MKV)"]
    writer --> folder["Destination Folder"]
    writer --> meta["SQLite Metadata & Thumbnail"]
    writer --> notif["Notification Service (Corner Popup)"]
    meta --> library["Clip Library & Trim Editor"]
    library --> export["Trim / Re-encode / Share Export"]
```

---

## 4. Feature Specifications

### 4.1 Hotkey Capture & Recording Modes
- **Global Hotkeys:** Customizable key combinations (defaults: `Alt+F10` to save replay clip, `Alt+F9` to toggle manual recording).
- **Conflict Detection:** Warn users if a chosen hotkey is already registered by Windows or another app.
- **Recording Modes (Both Supported):**
  - **Replay Buffer (Instant Clip):** Continuously records the last `N` seconds in a rolling ring buffer; pressing the Save Clip hotkey flushes the buffer to a saved `.mp4` clip. Can be paused/resumed from the app or tray.
  - **Manual Recording (Start / Stop):** Toggle recording on/off with a separate hotkey; optional subtle indicator/toast confirming start and stop.
- **Debounce / Cooldown:** Prevent accidental double-saves on repeated key presses.

### 4.2 Clip Duration & Capture Quality
- **Duration Presets:** `15s`, `30s`, `60s`, `120s`, `300s`, plus custom duration input (applies to replay buffer window).
- **Video Settings:**
  - Resolution: Match display/game (source), `1440p`, `1080p`, `720p`.
  - Frame rate: `30 FPS`, `60 FPS` (optionally `120 FPS` if GPU supports).
  - Codec & Container: `H.264` in `.mp4` (maximum compatibility for sharing), crash-safe temp segments/MKV remuxed to `.mp4` on save.
  - Quality / Bitrate: Preset tiers (Low / Balanced / High / Custom Mbps).
- **Capture Target:** Configurable between primary monitor, user-selected monitor, or active/selected game window.

### 4.3 Audio Capture (Configurable in Settings)
- **Selectable Audio Mode (in App Settings):**
  - **System + Microphone (3-Track Separate) *(Default)*:** Writes **Track 1: Mixed (Game + Mic)** (`normalize=0`, plays both automatically in Windows/Discord/browsers/app preview), **Track 2: Game Audio Only** (clean track for editors & one-click mute-mic trim), and **Track 3: Microphone Only** (clean mic track for editors). MP4 `handler_name` metadata labels each track.
  - **System + Microphone (Mixed):** Mixes both sources into a single stereo track (`normalize=0`).
  - **System / Game Audio Only:** Excludes microphone completely.
  - **Per-Application Audio (Windows Process Loopback):** Currently uses system loopback fallback until process-loopback COM hooks are added.
- **Real-Time A/V Sync (Decoupled Architecture):** Video and audio run on **completely independent non-blocking pipelines** so audio never stalls video capture:
  - **Video:** Dedicated FFmpeg capture process streams MPEG-TS (`-f mpegts -mpegts_flags +resend_headers pipe:1`) into a Rust **in-memory RAM GOP ring buffer** (`VideoRamRing`, split on 1-second IDR keyframe `RAI` boundaries, automatic 256 MB–1 GB RAM cap, zero constant SSD wear). Uses zero-copy GPU D3D11 (`ddagrab → h264_nvenc / h264_amf` with `-bf 0 -forced-idr 1 -g <fps>`) at native resolution and falls back automatically to `ddagrab + hwdownload` (for AMD/Intel QSV/scaled/x264) and `gdigrab`.
  - **Audio:** Independent `cpal` WASAPI loopback & mic threads feed **48 kHz stereo `s16le` PCM** into wall-clock-locked **RAM ring buffers** (`AudioRamRing`) paced by a 1 ms Windows multimedia timer (`timeBeginPeriod(1)`) that pads exact elapsed silence frames whenever WASAPI loopback goes silent.
  - **Save:** On hotkey press, the instant transparent toast fires (~30 ms), while the exact matching wall-clock `[t_video_start .. t_video_end]` window is snapshotted from both video and audio RAM rings and muxed cleanly (`-c:v copy` + 3 AAC tracks + `+faststart`).
- **Live Telemetry:** FFmpeg `-progress pipe:2` streams live captured FPS and dropped frames alongside real RAM usage (MB) and buffered seconds into the UI.
- **Controls:** Input/output device selectors, independent gain sliders, and mic mute toggle.

### 4.4 Destination Folder & File Management
- **Destination Folder Picker:** Native OS folder browser with writable-path and free-space check.
- **Default Path:** Standard Windows videos directory (`C:\Users\<user>\Videos\GameClips`), configurable to any folder.
- **Naming Template:** Configurable pattern, e.g., `{game}_{yyyy-MM-dd}_{HH-mm-ss}.mp4` or `Clip_{yyyy-MM-dd}_{HH-mm-ss}.mp4`.
- **Subfolder Option:** Optionally group clips by game/executable name.
- **Temp Buffer Location:** Keep temporary/segment buffer files separate from the final destination folder (or in RAM when configured).
- **Storage Guardrails:** Warn when disk free space drops below a threshold (e.g., 5 GB).

### 4.5 Capture Notifications
- **Trigger Events:** Clip saved, recording started/stopped, capture failed/error (e.g., disk full, encoder error).
- **Screen Position:** Selectable corner:
  - Top-Left
  - Top-Right *(recommended default)*
  - Bottom-Left
  - Bottom-Right
- **Multi-Monitor Support:** Option to show notification on the captured display, primary display, or a chosen monitor.
- **Customization:**
  - Display duration (e.g., 2–8 seconds).
  - Margin / padding offset from screen edge.
  - Optional sound chime (volume / mute / custom sound).
  - Minimal vs. rich style (e.g., clip duration + thumbnail preview vs. compact icon + text).
  - Interactive click action (e.g., click toast to open clip in trimmer, optional hotkey/no-steal-focus behavior so it never minimizes the game!).
- **Rendering Mode:** Lightweight, non-focus-stealing, click-through corner toast window (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST`) plus optional sound chime. Includes a "Test Notification" button in settings so users can preview corner placement, margin, and chime volume live.

### 4.6 Clip Library, Dedicated Playback View & Ultra-Clean Trim
- **Library View:** Compact horizontal game folder pills (`40×40` auto-extracted game icon, name, clip count, total size, hover custom icon picker) or flat clip grid; preserves active game folder on Back navigation.
- **Dedicated Full-Page Playback View (`ClipPlayerView`):** Clicking any clip opens a clean full-page cinema viewer inside the app:
  - Top bar: `← Back`, inline-editable clip title, game icon + metadata, and primary action buttons (**Edit / Trim**, **Share (Copy File)**, **Explorer**, **Delete**).
  - Custom player controls (Play/Pause, smooth interactive seek bar, time readout, mute/volume slider, fullscreen, keyboard shortcuts `Space` / `←` / `→` / `M` / `F` / `Esc`).
- **Ultra-Clean Trim Mode:** Clicking **Edit / Trim** reveals a minimal **In / Out** trim bar right underneath the video + Loop toggle + **`Save Clip`** button, with secondary options (Save as Copy vs. Overwrite, Output Name, Fast Lossless vs. Frame-Accurate Re-encode, Exclude Mic Track) tucked neatly inside a small **Options** popover.

### 4.7 Sharing & Export (Local-First)
- **Copy File to Clipboard:** Writes the `.mp4` file handle (`CF_HDROP`) to the Windows clipboard so users can press `Ctrl+V` directly in Discord, Slack, Explorer, or email.
- **Open in Explorer:** Opens Windows Explorer with the clip file selected (`/select`).
- **Drag-and-Drop Export:** Drag a clip card straight from the library into another app or folder.
- **Post-v1 Backlog:** Size-target compression presets (e.g., `< 10 MB` / `< 25 MB` for chat apps) and optional direct cloud/webhook uploads.

### 4.8 Smart Auto-Clip Engine, Offline Voice Command & Supported Games (`v0.6.0`)
- **Dedicated `Auto-Clip` Sidebar Page (`AutoClipView.tsx`):** Master switch, configurable **After-Roll Delay** (default `4s`, `0–15s`), configurable **Cooldown** (default `20s`, `5–120s`), **Test Trigger** button, and **Captured This Session** visual 16:9 thumbnail cards (with trigger badge, game icon, Watch, Copy, and Delete — synced immediately when clips are deleted anywhere).
- **Offline Voice Command (`"PeakFrame, clip that"` — `speech.rs`):**
  - 100% pure-Rust `tract-onnx` running **NVIDIA NeMo QuartzNet 15x5** (`75.6 MB` FP32 Conv1D CTC, pure-Rust 64-band log-mel frontend, zero external DLLs) gated by VAD (`0%` CPU while quiet).
  - Strictly requires the `"PeakFrame"` wake word + customizable phrases (default: `"PeakFrame, clip that"`, `"PeakFrame, save that"`, `"PeakFrame kaydet"` with phonetic fuzzy matching for English & Turkish), saves immediately (`0s` after-roll), and shows `Last heard` live on the Auto-Clip page.
- **Microphone Reaction Triggers (Works on All Games — `auto_clip.rs`):**
  - **Voice / Hype Spike Detector:** Live dB meter + threshold marker (`-35` to `-2 dB`) + sustained hold duration (`150–1200 ms`).
  - **On-Device AI Laughter & Cheering (`tract-onnx` + YAMNet ONNX):** Peak-normalized **AGC** (up to `+26 dB` for quiet headset mics), **Noisy-OR** aggregation across all 9 AudioSet laughter/cheering subclasses (`13..=19`, `66`, `67`), 2-window EMA smoothing, and a **live Top-3 Detected Sounds** readout so users can tune sensitivity live.
- **Supported Games Catalog (`game_profiles.rs` — 100% Anti-Cheat Safe, Modular for Future Games):**
  - **Rocket League** *(currently the sole active game; catalog remains extensible for more games later)*: Uses a **warm persistent WinRT OCR worker** (~25 ms/frame) sampling **2 frames/sec** from the newest RAM GOP covering:
    - **Online / Private Matches:** Scoreboard increment (`BLUE | TIME | ORANGE`), EN/TR Goal/Save/Overtime banners (`SCORED`, `GOL ATTI`, `+100 GOL`, `EPIC SAVE`, `DESTANSI KURTARIŞ`, `OVERTIME`, `UZATMA`), with menu/shop false-positive filtering.
    - **Free Play (`Serbest Oyun`):** Goal Speed banners (`KM/S`, `MPH`, `GOL HIZI`, `GOAL SPEED`) plus a Free Play goal-explosion audio boom + HUD-reset fallback when Goal Speed text is off.
- **Clip Tagging:** Auto-captured clips store `trigger_reason` in SQLite (e.g., `Auto · Voice Command`, `Auto · Laughter`, `Auto · Goal`) and display a lightning badge in the Library, Auto-Clip cards, and Clip Player.

---

## 5. Data & Configuration Schema (Draft)

### `settings.json` (Conceptual)
```json
{
  "hotkeys": {
    "saveClip": "Alt+F10",
    "toggleRecording": "Alt+F9"
  },
  "capture": {
    "mode": "replay_buffer",
    "durationSeconds": 30,
    "resolution": "source",
    "fps": 60,
    "encoder": "auto",
    "bitrateMbps": 20,
    "audioMode": "system_and_mic_separate"
  },
  "storage": {
    "destinationFolder": "C:/Users/<user>/Videos/GameClips",
    "groupByGame": true,
    "filenameTemplate": "{game}_{yyyy-MM-dd}_{HH-mm-ss}"
  },
  "notifications": {
    "enabled": true,
    "position": "top-right",
    "monitor": "captured",
    "durationMs": 3500,
    "playSound": true,
    "soundVolume": 0.6
  },
  "trim": {
    "defaultMode": "lossless_fast",
    "saveBehavior": "new_copy"
  }
}
```

### Clip Index Entry (SQLite `clips` table — conceptual)
| Field | Type | Notes |
| --- | --- | --- |
| `id` | TEXT (UUID) | Primary key |
| `file_path` | TEXT | Full path to clip file |
| `thumbnail_path` | TEXT | Cached preview image |
| `title` | TEXT | User-editable display title |
| `source_app` | TEXT | Detected window/game name (nullable) |
| `duration_ms` | INTEGER | Clip duration |
| `file_size_bytes` | INTEGER | File size on disk |
| `width` / `height` / `fps` | INTEGER | Stream metadata |
| `has_separate_mic_track` | BOOLEAN | For multi-track trimming |
| `parent_clip_id` | TEXT | Nullable; links trimmed copy to original |
| `created_at` | TEXT (ISO-8601) | Capture timestamp |

---

## 6. Performance, Reliability & UX Considerations

- **Never steal focus:** Capture notifications must use non-activating, click-through window styles (`WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST` on Windows) so games never minimize or drop input.
- **System Tray Presence:** Minimize to tray while running in the background; show recording/buffer active status.
- **Crash Safety:** Write temporary segments safely or remux MKV → MP4 after save so a crash/power loss does not corrupt finished clips.
- **Resource Budget Target (while gaming):** Low single-digit CPU usage when hardware encoding is active; configurable RAM cap for replay buffer.
- **HDR / Multi-GPU Awareness:** Documented as a post-MVP spike (tone-mapping HDR → SDR for shareable clips).

---

## 7. Security & Privacy

- All captures and configuration remain **local-first** unless the user explicitly configures an external share/upload integration.
- No telemetry enabled by default.
- Any API keys/webhooks for third-party uploads will be stored securely in OS credential storage (Windows Credential Manager).

---

## 8. Confirmed Decisions & Remaining Items

| # | Topic | Decision | Status |
| --- | --- | --- | --- |
| 1 | Platform & Tech Stack | Windows-only with **Tauri v2** (Rust backend + React/TypeScript UI) — confirmed to install missing toolchain | ✅ Confirmed |
| 2 | Capture Mode | **Both** — rolling replay buffer + manual start/stop recording | ✅ Confirmed |
| 3 | Audio Capture | **Configurable in Settings**; default: system/game + mic on **separate tracks** | ✅ Confirmed |
| 4 | Notification Behavior | Non-focus-stealing **corner toast** (4 corners + monitor choice) + optional **sound chime** | ✅ Confirmed |
| 5 | Sharing Workflow | **Local-first**: Copy file to clipboard + Open in Explorer / drag-and-drop | ✅ Confirmed |
| 6 | Trim Editor Scope | **Simple & fast**: In/Out handles, lossless + accurate re-encode, **save as new copy** by default | ✅ Confirmed |
| 7 | App Name & Branding | **PeakFrame** (`com.peakframe.desktop`) with automatic migration from legacy `ProjectGameClip` data dir | ✅ Confirmed |

### Development Environment Status (Audited 2026-12-21)
| Tool / Runtime | Status | Details |
| --- | --- | --- |
| **WebView2 Runtime** | ✅ Ready | Installed (`159.0.4402.55`) |
| **FFmpeg / FFprobe** | ✅ Ready | `N-127043` GPL win64 (`ddagrab`, `gdigrab`, `dshow`, `h264_nvenc`, `h264_amf`, `h264_qsv`, `hevc_*`, `av1_*`, `libx264`) |
| **Node.js (LTS)** | ✅ Ready | `v26.15.1` (`npm.cmd 11.21.3`) |
| **Rust (`rustup` / `cargo`)** | ✅ Ready | `rustc 1.100.1` / `cargo 1.100.1` |
| **VS C++ Build Tools** | ✅ Ready | MSVC `14.44.35207` + Windows SDK `10.0.26100.0` (note: invoke via `vcvars64.bat` if `link.exe` isn't on shell `PATH`) |

---

## 9. Implemented Project Layout (`v0.1`)

```text
Project Game Clip/
├── index.html                  # Main window entry
├── toast.html                  # Lightweight corner notification window entry
├── src/
│   ├── App.tsx                 # Shell, sidebar, status card, event wiring
│   ├── api.ts                  # Typed Tauri IPC wrappers & formatters
│   ├── types.ts                # Shared TypeScript models
│   ├── styles.css              # Dark studio theme & timeline/toast styles
│   ├── components/
│   │   ├── LibraryView.tsx     # Compact game folder pills & clip grid
│   │   ├── ClipPlayerView.tsx  # Full-page dedicated player, custom controls & ultra-clean trim bar
│   │   ├── CaptureView.tsx     # Replay buffer, manual recording & live FPS/RAM telemetry
│   │   └── SettingsView.tsx    # Hotkeys, video, audio, storage, 4-corner toast picker
│   └── toast/
│       └── ToastApp.tsx        # Non-activating toast renderer + Web Audio chime
└── src-tauri/
    ├── tauri.conf.json         # Dual-window config (main + transparent toast), asset protocol
    ├── capabilities/default.json
    ├── icons/                  # Generated PNG + multi-size ICO app icons
    └── src/
        ├── main.rs / lib.rs    # Tauri v2 builder, tray menu, close-to-tray
        ├── models.rs           # Shared serde structs
        ├── settings.rs         # JSON config persistence, filename templates, unit tests
        ├── windows_util.rs     # Toast Win32 styles/corner positioning, CF_HDROP clipboard, Explorer
        ├── db.rs               # Bundled SQLite clip index + folder scanner
        ├── ffmpeg.rs           # Encoder probing, ffprobe, thumbnails, fast/accurate trim
        ├── audio.rs            # WASAPI loopback + mic capture via cpal (ring buffer & WAV)
        ├── capture.rs          # Rolling segment replay buffer + manual MKV recording + mux/tail-trim
        └── commands.rs         # Tauri IPC commands, global hotkeys, toast orchestration
```

- **Game Name Cleanup:** Automatically strips technical engine suffixes from window titles and folder names (e.g., `Rocket_League_(64-bit,_DX11,_Cooked)` → `Rocket League`).
- **Library Organization:** Configurable `groupLibraryByGame` setting (default `true`) renders compact **horizontal game folder pills** sized to each game's `40×40` icon, name, clip count, and total size, with a breadcrumb drill-in (showing the game icon).
- **Universal Game Icon Extraction:**
  - Automatically extracts and caches icons as PNGs in `game_icons/` (indexed in SQLite `game_icons` table) for **any game** via two paths:
    1. Live capture: `active_window_exe()` (`GetWindowThreadProcessId` + `QueryFullProcessImageNameW`) extracts the highest-res icon (up to `256×256` via `PrivateExtractIconsW`) directly from the running game executable.
    2. Existing / scanned folders: `find_installed_game_icon()` searches Windows Uninstall Registry entries (Steam, Epic, Riot, EA, Ubisoft, GOG, standalone) for matching `DisplayIcon` files (`.ico`, `.exe`, `.png`, extracting largest embedded PNG-in-ICO frame directly).
  - Fallback & customization: Displays the game's initial if no icon is found, plus a hover **Change game icon** button (`ImagePlus`) allowing users to pick any `.png`/`.ico`/`.exe`/`.jpg`/`.webp` file (`set_custom_game_icon`).

### Implementation Notes & Known v0.2 Caveats
- **Per-Application Audio Mode:** Selectable in settings (`per_app`), currently falls back to default system loopback until Windows process-loopback COM hooks are added in a follow-up update.
- **Downscaled NVENC Capture:** Native resolution (`source` or matching monitor height) runs 100% zero-copy on GPU (`ddagrab → h264_nvenc -tune hq -spatial-aq 1 -temporal-aq 1 -bf 2 -fps_mode cfr`). Non-native downscaling uses `hwdownload` fallback until a compatible D3D11/CUDA scaler path is added.

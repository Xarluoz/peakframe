# PeakFrame v1.0 — User Guide

PeakFrame is a fast, lightweight, local-first Windows game clip recorder, auto-clipper, editor, and sharing utility built with **Tauri v2**, **Rust**, **FFmpeg**, and offline AI (**OpenAI Whisper** + **YAMNet**).

---

## 1. Quick Start

1. **Install or Launch PeakFrame** using the NSIS/MSI installer or standalone `peakframe.exe`.
2. **Start the Replay Buffer** from the bottom-left sidebar or **Capture & Buffer** page.
   - PeakFrame keeps the last *N* seconds (default `30s`) strictly in **RAM** — zero constant SSD wear and automatic sleep/wake recovery.
3. **Save a Highlight Anytime:**
   - Press **`Alt+F10`** (rebindable in **Settings → Hotkeys & Gamepad**),
   - Use your **Xbox/XInput controller combo** (e.g. `LB + RB + Back`),
   - Or say **`"PeakFrame, klip al"` / `"PeakFrame kaydet"` / `"PeakFrame, clip that"`**!
4. **Watch, Trim & Share** immediately from the **Library** tab.

---

## 2. Capture & Audio Modes

### Video & HDR
- **Hardware GPU Encoding:** Auto-selects **NVIDIA NVENC**, **AMD AMF**, or **Intel QuickSync** (falling back to CPU `libx264` only if needed), using zero-copy DXGI Desktop Duplication (`ddagrab`) for locked 60/120 FPS capture.
- **HDR-to-SDR Tone Mapping:** Enable **Settings → Capture & Video → HDR-to-SDR Tone Mapping** if you play on a Windows HDR display so shared clips look vibrant and natural everywhere.
- **Auto-Start with Windows:** Toggle **Start PeakFrame with Windows** + **Auto-Start Replay Buffer on Launch** for a seamless set-and-forget experience.

### Audio Modes
- **System + Mic (3-Track Separate)** *(default)*: Saves MP4 files with **Track 1 = Mixed** (works in Discord/Windows Media Player), **Track 2 = Game Only**, and **Track 3 = Mic Only** (for editors and muting your mic in the trim bar).
- **Per-Application Audio (WASAPI Process Loopback):** Isolates a single game or app's audio (excluding Discord/browsers) on Windows 10 (build 20348+) / Windows 11. Pick a specific running app or **Auto (Active Foreground Game)** in **Settings → Audio**.
- **System + Mic (Mixed)** or **System Only**.

### Manual Recording & Highlight Bookmarks
- Press **`Alt+F9`** to start/stop open-ended recordings.
- Press **`Alt+F8`** (or click **Bookmark Moment**) while recording to drop gold timestamp markers. Bookmarks appear as clickable pins on the player and trim timeline!

---

## 3. Smart Auto-Clip & Offline Turkish/English Voice AI

Open the **Auto-Clip** tab — live microphone monitoring starts **automatically** while you are on this page (no extra test button needed).

### Voice Commands (OpenAI Whisper via `whisper.cpp`)
- Choose your offline Whisper model:
  - **Whisper Large-v3 Turbo Q5 (~574 MB)** *(Recommended)* — highest accuracy for **Turkish** and **English** (including mixed phrases like *"PeakFrame, klip al"* or *"PeakFrame kaydet"*).
  - **Whisper Small Q5 (~190 MB)** — lighter & faster on lower-spec CPUs.
- Choose Language (**Turkish**, **Auto-Detect**, or **English**) and click **Download Whisper**.
- Add or remove custom wake phrases; PeakFrame always requires the wake word so normal voice chat won't false-trigger clips.

### Microphone Reactions
- **Voice / Hype Spike:** Triggers when your mic stays above the dB threshold for the configured duration.
- **AI Laughter & Cheering (`BETA`):** Uses local **YAMNet ONNX** audio classification with automatic gain control and confidence threshold (default `55%`).

### Supported Games — Rocket League
- Anti-cheat-safe offline Windows WinRT HUD vision — **zero game injection**.
- Toggle **`Only my goals: ON`** to capture **only your own goals** (using personal top-right `GOL/GOAL +100` medals + automatic local player detection from Rocket League's local log file — no username entry required!). Turn **`Only my goals: OFF`** to clip any match goal.
- Also supports **Free Play Goals**, **Epic Saves**, and **Overtime**.

---

## 4. Clip Library, Trim Editor & Sharing

- **Native Drag-and-Drop:** Drag any clip card from the Library directly into **Discord**, **File Explorer**, **Slack**, or your video editor.
- **Copy File (`CF_HDROP`):** Click **Copy File** and press `Ctrl+V` anywhere.
- **Trim Editor (`Edit / Trim`):**
  - Drag **In / Out** handles (or press `I` / `O`) over the **live audio waveform** and clickable **gold bookmark pins**.
  - Toggle **`9:16`** for a live Shorts/TikTok/Reels vertical center crop guide and export.
  - Open **Options** to add a **burn-in text caption** (Top / Center / Bottom), **exclude your microphone track**, or choose a **Discord size target**.
- **Export / Discord Menu:**
  - 1-click **Compress for Discord (`< 10 MB`)** or **Nitro (`< 25 MB`)** — automatically calculates optimal video/audio bitrate and copies the result to your clipboard.
  - 1-click **Upload to Discord Webhook** (configure your channel webhook URL in **Settings → Destination & Sharing**; clips over 10 MB are automatically compressed before upload).

---

## 5. Resilience & Troubleshooting

- **Low Disk Space Guard:** PeakFrame warns when your destination drive drops below 2 GB free and blocks saving below 250 MB to prevent corrupted files.
- **Missing Folder Recovery:** If an external clip drive is unplugged, PeakFrame automatically falls back to `Videos\GameClips`.
- **Sleep / Wake Recovery:** A background health monitor restarts the replay buffer automatically if Windows sleeps/wakes or a fullscreen display mode resets DXGI capture.
- **Mixed-DPI Multi-Monitor Toasts:** Corner notifications scale dynamically to the target display's DPI so they never clip off-screen.
- **FFmpeg Requirement:** Ensure `ffmpeg.exe` and `ffprobe.exe` are available on your Windows `PATH`.

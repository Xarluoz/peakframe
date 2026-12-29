# PeakFrame

A lightweight, local-first Windows desktop application for capturing, auto-clipping, editing, and sharing game clips — built with **Tauri v2**, **Rust**, **React/TypeScript**, **FFmpeg**, and offline AI (**OpenAI Whisper** + **YAMNet**).

## Documentation
- [User Guide](docs/USER_GUIDE.md) — Quick start, Turkish/English Whisper voice commands, Per-App audio, Trim & Discord sharing
- [Design Document](docs/DESIGN.md) — Architecture, feature specs, and project layout
- [To-Do List](docs/TODO.md) — Development checklist by phase
- [Roadmap & Progress](docs/ROADMAP.md) — Release milestones and change log

## PeakFrame v1.0.0 Highlights
- **Decoupled RAM Replay Buffer** (zero constant SSD wear, NVIDIA NVENC / AMD AMF / Intel QSV / x264, optional **HDR-to-SDR** tone mapping, automatic **sleep/wake recovery**, low-disk & missing-folder protection).
- **True Per-Application Audio** (native Windows 10/11 WASAPI Process Loopback isolating a single game/app) + 3-track MP4 audio (Mixed + Game + Mic).
- **Offline OpenAI Whisper Voice AI (`whisper.cpp`)** — accurate **Turkish & English** voice commands (`"PeakFrame, klip al"`, `"PeakFrame kaydet"`, `"PeakFrame, clip that"`) with selectable **`Large-v3 Turbo Q5`** and **`Small Q5`** models, plus automatic live mic monitoring on the Auto-Clip page.
- **Smart Auto-Clip Triggers** — Rocket League **`Only my goals`** HUD vision (personal medals + silent local handle detection, zero username entry), Voice/Hype spikes, and AI Laughter (`BETA`).
- **Pro Trim Editor & Instant Sharing** — Audio **waveform preview**, clickable **highlight bookmarks** (`Alt+F8`), **9:16 vertical crop**, **burn-in text captions**, **native Windows OLE drag-and-drop**, **`<10 MB` / `<25 MB` Discord compression**, and optional **Discord Webhook** upload.
- **Controller Combo & Auto-Start** — XInput gamepad clip combo (`LB+RB+Back`, etc.), single-instance tray behavior, mixed-DPI multi-monitor corner toasts, and **Start with Windows**.

## Build & Run (Windows PowerShell)
Note: If `npm` is blocked by execution policy, use `npm.cmd` / `npx.cmd`. If `link.exe` is not on your shell `PATH`, initialize `vcvars64.bat` first.

```powershell
# Run frontend dev server + Tauri desktop app
cmd.exe /c '"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" && npx.cmd tauri dev'

# Run Rust unit tests
cmd.exe /c '"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" && cargo test --manifest-path src-tauri/Cargo.toml'

# Build standalone release executable + NSIS/MSI installers
cmd.exe /c '"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" && npx.cmd tauri build'
```

Compiled release binary location: `src-tauri\target\release\peakframe.exe`  
Installer bundles: `src-tauri\target\release\bundle\nsis\` and `src-tauri\target\release\bundle\msi\`

## Codebase Knowledge Graph (Graphify)
This project uses [Graphify](https://github.com/Graphify-Labs/graphify) (`graphifyy`) for fast AST-based codebase navigation (configured in `.agents/rules/graphify.md` and `.graphifyignore`).

```powershell
graphify update .
graphify query "capture"
```

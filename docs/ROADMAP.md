# PeakFrame — Roadmap & Progress

> **Last Updated:** 2026-12-28  
> **Current Version:** **PeakFrame v1.0.0** — Feature-Complete Release  
> **Overall Status:** 🟢 All v1.0 Phases + High-Value Backlog Complete (Whisper Turkish/EN Voice AI, Per-App WASAPI Loopback, Native OLE Drag-Drop, Discord `<10/25 MB` & Webhook, Trim Waveform + 9:16 + Captions, Gamepad Combo, HDR→SDR, Bookmarks, Auto-Start, Resilience & Installer)

---

## 1. Current Progress Snapshot

| Phase | Name | Status | Progress | Key Deliverable |
| --- | --- | --- | --- | --- |
| **Phase 0** | Discovery, Design & Setup | 🟢 Complete | 100% | Branded **PeakFrame**, Design docs, Tauri v2 + Graphify |
| **Phase 1** | Core Capture Engine | 🟢 Complete | 100% | RAM GOP ring buffer, GPU encode, HDR→SDR, **True Per-App WASAPI Process Loopback**, Gamepad combo, Bookmarks |
| **Phase 2** | Settings & Notifications | 🟢 Complete | 100% | Full settings UI, Auto-Start with Windows, mixed-DPI 4-corner toast + chime, tray menu |
| **Phase 3** | Library, Player & Trim | 🟢 Complete | 100% | Game folder pills + universal icons, **Waveform timeline**, **9:16 vertical crop**, **Burn-in Captions**, Bookmark pins |
| **Phase 4** | Sharing & Export | 🟢 Complete | 100% | `CF_HDROP` clipboard, **Native OLE Drag-Drop**, **`<10 MB` / `<25 MB` Discord Compression**, **Discord Webhook upload** |
| **Phase 4.5** | Smart Auto-Clip & Voice AI | 🟢 Complete | 100% | **OpenAI Whisper (`large-v3-turbo` & `small`) Turkish/EN**, auto-live mic test, Laughter AI (`BETA`, 55%), Rocket League **`Only my goals`** (zero-username) |
| **Phase 5** | Polish, Resilience & Packaging | 🟢 Complete | 100% | Sleep/wake buffer recovery, low-disk & missing-folder guards, parallel startup, NSIS/MSI installer & [USER_GUIDE.md](./USER_GUIDE.md) |

---

## 2. Roadmap Timeline & Dependencies

```mermaid
flowchart LR
    P0["Phase 0: Discovery & Setup (Done)"] --> P1["Phase 1: Capture + Per-App Audio (Done)"]
    P1 --> P2["Phase 2: Settings & Mixed-DPI Toast (Done)"]
    P1 --> P3["Phase 3: Library, Waveform, 9:16 & Captions (Done)"]
    P2 --> P4["Phase 4: OLE Drag, Discord 10/25MB & Webhook (Done)"]
    P3 --> P4
    P4 --> P45["Phase 4.5: Whisper TR/EN & RL Only-My-Goals (Done)"]
    P45 --> P5["Phase 5: Resilience, Auto-Start & v1.0 Installer (Done)"]
```

---

## 3. Change Log
- **2026-12-28 (v1.0.0 — Full Roadmap & Turkish Whisper AI Release):**
  - **Voice AI (Turkish + English):** Replaced English-only QuartzNet with persistent offline **OpenAI Whisper (`whisper.cpp`)**, supporting selectable **`Large-v3 Turbo Q5` (~574 MB)** and **`Small Q5` (~190 MB)** models, `tr`/`en`/`auto` language selection, wake-phrase `initial_prompt` hinting, and Turkish + English phonetic wake-word matching.
  - **Auto-Clip UI & Rocket League:** Added **`BETA`** badge and bumped default confidence to `55%` on AI Laughter; removed the manual Mic Test button (mic & voice now test automatically while Auto-Clip is open); cleaned up Supported Games copy, removed username input, and added **`Only my goals`** toggle powered by upscaled top-right personal medal OCR + silent `Launch.log` player detection.
  - **Per-App Audio, Gamepad, HDR & Bookmarks:** Implemented native Windows 10/11 WASAPI Process Loopback (`ActivateAudioInterfaceAsync`), XInput gamepad clip combo (`LB+RB+Back` etc.), HDR-to-SDR Hable tone mapping, and manual recording highlight bookmarks (`Alt+F8`) persisted in SQLite.
  - **Sharing & Trim Pro Tools:** Upgraded card drag-and-drop to native Windows Shell OLE `DoDragDrop` (`CF_HDROP`), added `<10 MB` / `<25 MB` Discord size-target compression & direct Discord Webhook upload, and upgraded the Trim Editor with FFmpeg audio waveform preview, 9:16 vertical crop (with live guide), and burn-in text captions (with live preview).
  - **Resilience & Packaging:** Added Auto-Start with Windows (`HKCU\...\Run`), sleep/wake stalled-buffer auto-recovery watchdog, low-disk-space warning/guard, missing-folder auto-recovery, mixed-DPI toast sizing, parallel encoder probing, async startup scan, [USER_GUIDE.md](./USER_GUIDE.md), and v1.0.0 NSIS/MSI installer build.
- **2026-12-28 (v0.6.0–v0.7.0):** Single-instance window focus, visual Auto-Clip session cards, AGC + Noisy-OR YAMNet laughter, initial Rocket League HUD OCR.
- **2026-12-28 (v0.3–v0.5):** PeakFrame rebrand, decoupled RAM GOP ring buffer, dedicated full-page `ClipPlayerView`, compact game folder pills + universal icon extraction.
- **2026-12-21–22 (v0.1–v0.2):** Initial Tauri v2 implementation, 3-track MP4 audio, transparent corner toast.

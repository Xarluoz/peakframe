import { invoke } from "@tauri-apps/api/core";
import type {
  AiModelInfo,
  AppSettings,
  AudioTrackInfo,
  AutoClipStatus,
  CaptureStatus,
  ClipEntry,
  ClipWaveform,
  ModelDownloadProgress,
  RunningAppInfo,
  StorageInfo,
  SystemCapabilities,
  TrimRequest,
  VoiceTestResult,
} from "./types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

// =========================================================
// Browser Preview Mock Layer (used ONLY outside Tauri desktop runtime)
// =========================================================
const previewListeners = new Map<string, Set<(payload?: unknown) => void>>();

export function emitPreviewEvent(event: string, payload?: unknown) {
  const set = previewListeners.get(event);
  if (!set) return;
  for (const fn of set) fn(payload);
}

export function onPreviewEvent(event: string, handler: (payload?: unknown) => void): () => void {
  let set = previewListeners.get(event);
  if (!set) {
    set = new Set();
    previewListeners.set(event, set);
  }
  set.add(handler);
  return () => {
    set?.delete(handler);
  };
}

let previewSettings: AppSettings = {
  hotkeys: {
    saveClip: "Alt+F10",
    toggleRecording: "Alt+F9",
    addBookmark: "Alt+F8",
  },
  capture: {
    durationSeconds: 30,
    resolution: "1080p",
    fps: 60,
    encoder: "auto",
    bitrateMbps: 20,
    monitorIndex: 0,
    autoStartBuffer: true,
    audioMode: "system_and_mic_separate",
    micDevice: null,
    outputDevice: null,
    systemVolume: 1.0,
    micVolume: 1.0,
    micMuted: false,
    targetApp: null,
    targetApps: [],
    hdrToSdr: false,
    startWithWindows: true,
    startInTray: true,
    gamepadComboEnabled: false,
    gamepadCombo: "LB+RB+Back",
  },
  storage: {
    destinationFolder: "C:\\Users\\Player\\Videos\\GameClips",
    groupByGame: false,
    groupLibraryByGame: true,
    filenameTemplate: "{game}_{yyyy-MM-dd}_{HH-mm-ss}",
    discordWebhookUrl: null,
  },
  notifications: {
    enabled: true,
    position: "top-right",
    monitor: "captured",
    durationMs: 3500,
    marginPx: 20,
    playSound: true,
    soundVolume: 0.6,
  },
  trim: {
    defaultMode: "lossless_fast",
    saveBehavior: "new_copy",
  },
  autoClip: {
    enabled: true,
    afterRollSecs: 4,
    cooldownSecs: 20,
    micHypeEnabled: true,
    micHypeThresholdDb: -14,
    micHypeHoldMs: 350,
    micLaughterEnabled: false,
    micLaughterConfidence: 0.55,
    voiceCommandEnabled: true,
    voiceCommandPhrases: ["PeakFrame, clip that"],
    voiceCommandModel: "whisper-base-en",
    voiceCommandLanguage: "auto",
  },
  onboardingCompleted: false,
};

const previewInstalledModels = new Set<string>();
let previewLoadedSpeechModel: string | null = null;
let previewYamnetLoaded = false;
const previewDownloads: Record<string, ModelDownloadProgress> = {};

const PREVIEW_MODEL_META: Record<
  string,
  {
    name: string;
    kind: string;
    languageBadge: string | null;
    runtimeBadge: string | null;
    recommended: boolean;
    description: string;
    expectedSizeLabel: string;
    totalBytes: number;
  }
> = {
  "whisper-base-en": {
    name: "Whisper Base EN (Q5)",
    kind: "speech",
    languageBadge: "English",
    runtimeBadge: "Whisper.cpp",
    recommended: true,
    description:
      "Recommended — compact, fast English-only Whisper with wake-phrase prompt conditioning.",
    expectedSizeLabel: "~57 MB",
    totalBytes: 59_721_011,
  },
  "whisper-small": {
    name: "Whisper Small (Q5)",
    kind: "speech",
    languageBadge: "Multilingual",
    runtimeBadge: "Whisper.cpp",
    recommended: true,
    description:
      "Recommended — balanced multilingual Whisper, great for Turkish & English wake phrases.",
    expectedSizeLabel: "~181 MB",
    totalBytes: 190_085_487,
  },
  "moonshine-base-en": {
    name: "Moonshine Base",
    kind: "speech",
    languageBadge: "English",
    runtimeBadge: "Sherpa-ONNX",
    recommended: false,
    description:
      "Fast, high-accuracy speech recognition with variable-length encoder (~80ms CPU).",
    expectedSizeLabel: "~274 MB",
    totalBytes: 286_929_760,
  },
  "moonshine-tiny-en": {
    name: "Moonshine Tiny",
    kind: "speech",
    languageBadge: "English",
    runtimeBadge: "Sherpa-ONNX",
    recommended: false,
    description:
      "Ultra-fast lightweight English voice command AI with variable-length attention (~40ms CPU).",
    expectedSizeLabel: "~118 MB",
    totalBytes: 123_967_539,
  },
  "whisper-small-en": {
    name: "Whisper Small EN (Q5)",
    kind: "speech",
    languageBadge: "English",
    runtimeBadge: "Whisper.cpp",
    recommended: false,
    description:
      "High-accuracy English-only Whisper with wake-phrase prompt conditioning & short-window speedup.",
    expectedSizeLabel: "~181 MB",
    totalBytes: 190_098_681,
  },
  "whisper-base": {
    name: "Whisper Base (Q5)",
    kind: "speech",
    languageBadge: "Multilingual",
    runtimeBadge: "Whisper.cpp",
    recommended: false,
    description: "Ultra-fast lightweight multilingual Whisper with prompt conditioning.",
    expectedSizeLabel: "~57 MB",
    totalBytes: 59_707_625,
  },
  yamnet: {
    name: "YAMNet Laughter & Cheering AI (BETA)",
    kind: "laughter",
    languageBadge: null,
    runtimeBadge: "ONNX",
    recommended: false,
    description: "Offline sound classifier for laughter, giggles, and cheering reactions.",
    expectedSizeLabel: "~15 MB",
    totalBytes: 16_061_896,
  },
};

function buildPreviewAiModels(): AiModelInfo[] {
  return Object.entries(PREVIEW_MODEL_META).map(([id, meta]) => {
    const installed = previewInstalledModels.has(id);
    return {
      id,
      name: meta.name,
      kind: meta.kind,
      languageBadge: meta.languageBadge,
      runtimeBadge: meta.runtimeBadge,
      recommended: meta.recommended,
      description: meta.description,
      expectedSizeLabel: meta.expectedSizeLabel,
      installed,
      loaded: id === "yamnet" ? previewYamnetLoaded : previewLoadedSpeechModel === id,
      active: id === "yamnet" ? previewYamnetLoaded : previewSettings.autoClip.voiceCommandModel === id,
      sizeBytes: installed ? meta.totalBytes : 0,
      filePath: `C:\\Users\\Player\\AppData\\Local\\PeakFrame\\models\\${id}`,
    };
  });
}

function buildPreviewAutoStatus(): AutoClipStatus {
  const modelId = previewSettings.autoClip.voiceCommandModel;
  const installedSpeech = Array.from(previewInstalledModels).filter((id) => id !== "yamnet");
  const installed = previewInstalledModels.has(modelId);
  const loaded = previewLoadedSpeechModel === modelId;
  return {
    active: false,
    micTestActive: true,
    voiceTestRecording: false,
    micTestError: null,
    micLevelDb: -42.5,
    laughterScore: 0.04,
    topAudioClass: "Silence",
    topPredictions: [],
    yamnetInstalled: previewInstalledModels.has("yamnet"),
    yamnetLoaded: previewYamnetLoaded,
    speechModelInstalled: installed,
    speechModelLoaded: loaded,
    installedSpeechModels: installedSpeech,
    speechModelId: modelId,
    speechModelLabel: PREVIEW_MODEL_META[modelId]?.name ?? modelId,
    speechEngineBackend: loaded ? "Preview Ready" : installed ? "Installed (Not Loaded)" : "Not Installed",
    speechError: null,
    lastVoiceTranscript: null,
    lastVoiceMatchedPhrase: null,
    lastVoiceLatencyMs: null,
    cooldownRemainingSecs: 0,
    pendingAfterRoll: null,
    recentTriggers: [],
    activeDownloads: { ...previewDownloads },
  };
}

function simulatePreviewDownload(modelId: string, autoSelect = false) {
  if (previewDownloads[modelId]) return;
  const meta = PREVIEW_MODEL_META[modelId];
  const totalBytes = meta?.totalBytes ?? 120_000_000;
  let pct = 0;

  const emitProgress = (stage: string, p: number) => {
    const clamped = Math.min(100, Math.max(0, Math.round(p)));
    previewDownloads[modelId] = {
      modelId,
      stage,
      downloadedBytes: Math.round((totalBytes * clamped) / 100),
      totalBytes,
      percent: clamped,
    };
    emitPreviewEvent("model:download-progress", { ...previewDownloads });
  };

  emitProgress("downloading", 2);
  const timer = window.setInterval(() => {
    pct += 6 + Math.random() * 7;
    if (pct >= 100) {
      window.clearInterval(timer);
      emitProgress("loading", 100);
      window.setTimeout(() => {
        previewInstalledModels.add(modelId);
        if (modelId === "yamnet") {
          previewYamnetLoaded = true;
        } else if (autoSelect) {
          previewSettings = {
            ...previewSettings,
            autoClip: {
              ...previewSettings.autoClip,
              voiceCommandModel: modelId,
            },
          };
          previewLoadedSpeechModel = modelId;
        }
        delete previewDownloads[modelId];
        emitPreviewEvent("model:download-progress", { ...previewDownloads });
        emitPreviewEvent("autoclip:updated");
      }, 350);
    } else {
      emitProgress("downloading", pct);
    }
  }, 240);
}

// =========================================================
// Unified API (Tauri IPC in desktop app, Preview Mock in browser)
// =========================================================
export const api = {
  getSettings: () =>
    isTauriRuntime()
      ? invoke<AppSettings>("get_settings")
      : Promise.resolve(structuredClone(previewSettings)),

  updateSettings: (newSettings: AppSettings) => {
    if (isTauriRuntime()) {
      return invoke<AppSettings>("update_settings", { newSettings });
    }
    previewSettings = structuredClone(newSettings);
    emitPreviewEvent("autoclip:updated");
    return Promise.resolve(structuredClone(previewSettings));
  },

  getCapabilities: (): Promise<SystemCapabilities> =>
    isTauriRuntime()
      ? invoke<SystemCapabilities>("get_system_capabilities")
      : Promise.resolve({
          ffmpegFound: true,
          ffprobeFound: true,
          ffmpegVersion: "7.1 (Preview)",
          encoders: [
            { id: "h264_nvenc", label: "NVIDIA NVENC (GPU)", available: true, hardware: true },
            { id: "libx264", label: "x264 (CPU)", available: true, hardware: false },
          ],
          ddagrabAvailable: true,
          monitors: [
            {
              index: 0,
              name: "Primary Monitor",
              width: 2560,
              height: 1440,
              x: 0,
              y: 0,
              scaleFactor: 1,
              isPrimary: true,
            },
          ],
          inputDevices: [
            { name: "HyperX QuadCast S (USB Mic)", isDefault: true, kind: "input" },
            { name: "SteelSeries Arctis Nova Pro Mic", isDefault: false, kind: "input" },
          ],
          outputDevices: [
            { name: "Speakers (Realtek High Definition Audio)", isDefault: true, kind: "output" },
            { name: "Headphones (Arctis Nova Pro Game)", isDefault: false, kind: "output" },
          ],
          runningApps: [],
        }),

  getRunningApps: (): Promise<RunningAppInfo[]> =>
    isTauriRuntime() ? invoke<RunningAppInfo[]>("get_running_apps") : Promise.resolve([]),

  installFfmpeg: (): Promise<SystemCapabilities> =>
    isTauriRuntime()
      ? invoke<SystemCapabilities>("install_ffmpeg")
      : api.getCapabilities(),

  inspectStorage: (path: string): Promise<StorageInfo> =>
    isTauriRuntime()
      ? invoke<StorageInfo>("inspect_storage", { path })
      : Promise.resolve({
          path,
          exists: true,
          writable: true,
          freeBytes: 248 * 1024 * 1024 * 1024,
          totalBytes: 1024 * 1024 * 1024 * 1024,
        }),

  getStatus: (): Promise<CaptureStatus> =>
    isTauriRuntime()
      ? invoke<CaptureStatus>("get_capture_status")
      : Promise.resolve({
          bufferRunning: previewSettings.capture.autoStartBuffer,
          bufferPaused: false,
          manualRecording: false,
          manualElapsedSecs: 0,
          manualBookmarks: [],
          activeEncoder: "NVENC",
          captureBackend: "D3D11",
          bufferSegments: 30,
          bufferDurationSecs: previewSettings.capture.durationSeconds,
          bufferSeconds: previewSettings.capture.durationSeconds,
          bufferRamMb: 74,
          liveFps: previewSettings.capture.fps,
          droppedFrames: 0,
          lastError: null,
          lowDiskWarning: null,
          audioStatus: "Game + Mic",
        }),

  startBuffer: () =>
    isTauriRuntime()
      ? invoke<CaptureStatus>("start_buffer")
      : api.getStatus(),
  stopBuffer: () =>
    isTauriRuntime()
      ? invoke<CaptureStatus>("stop_buffer")
      : api.getStatus(),
  saveClipNow: () => invoke<ClipEntry>("save_clip_now"),
  toggleManualRecording: () => invoke<ClipEntry | null>("toggle_manual_recording"),
  addManualBookmark: () => invoke<number>("add_manual_bookmark"),
  testNotification: () =>
    isTauriRuntime() ? invoke<void>("test_notification") : Promise.resolve(),
  listClips: (): Promise<ClipEntry[]> =>
    isTauriRuntime() ? invoke<ClipEntry[]>("list_clips") : Promise.resolve([]),
  scanClipsFolder: (): Promise<ClipEntry[]> =>
    isTauriRuntime() ? invoke<ClipEntry[]>("scan_clips_folder") : Promise.resolve([]),
  renameClip: (id: string, newTitle: string) => invoke<ClipEntry>("rename_clip", { id, newTitle }),
  deleteClip: (id: string) => invoke<void>("delete_clip", { id }),
  trimClip: (req: TrimRequest) => invoke<ClipEntry>("trim_clip", { req }),
  getClipAudioTracks: (clipId: string): Promise<AudioTrackInfo[]> =>
    isTauriRuntime()
      ? invoke<AudioTrackInfo[]>("get_clip_audio_tracks", { clipId })
      : Promise.resolve([{ index: 0, label: "Mixed Audio", kind: "mixed" }]),
  getClipWaveform: (clipId: string, trackIndex?: number) =>
    invoke<ClipWaveform>("get_clip_waveform", { clipId, trackIndex: trackIndex ?? 0 }),
  extractAudioTrackPreview: (clipId: string, trackIndex: number) =>
    invoke<string>("extract_audio_track_preview", { clipId, trackIndex }),
  compressClipForDiscord: (clipId: string, targetSizeMb: number) =>
    invoke<ClipEntry>("compress_clip_for_discord", { clipId, targetSizeMb }),
  uploadClipToDiscord: (clipId: string) => invoke<string>("upload_clip_to_discord", { clipId }),
  copyClipToClipboard: (path: string) => invoke<void>("copy_clip_to_clipboard", { path }),
  startNativeDrag: (path: string) => invoke<void>("start_native_drag", { path }),
  openInExplorer: (path: string) => invoke<void>("open_in_explorer", { path }),
  getGameIcons: (): Promise<Record<string, string>> =>
    isTauriRuntime() ? invoke<Record<string, string>>("get_game_icons") : Promise.resolve({}),
  setCustomGameIcon: (gameName: string, sourcePath: string) =>
    invoke<string>("set_custom_game_icon", { gameName, sourcePath }),

  getAutoClipStatus: (): Promise<AutoClipStatus> =>
    isTauriRuntime()
      ? invoke<AutoClipStatus>("get_auto_clip_status")
      : Promise.resolve(buildPreviewAutoStatus()),

  startMicTest: (): Promise<AutoClipStatus> =>
    isTauriRuntime()
      ? invoke<AutoClipStatus>("start_mic_test")
      : Promise.resolve(buildPreviewAutoStatus()),

  stopMicTest: (): Promise<AutoClipStatus> =>
    isTauriRuntime()
      ? invoke<AutoClipStatus>("stop_mic_test")
      : Promise.resolve(buildPreviewAutoStatus()),

  startVoiceCommandTest: (): Promise<AutoClipStatus> =>
    isTauriRuntime()
      ? invoke<AutoClipStatus>("start_voice_command_test")
      : Promise.resolve(buildPreviewAutoStatus()),

  finishVoiceCommandTest: (): Promise<VoiceTestResult> =>
    isTauriRuntime()
      ? invoke<VoiceTestResult>("finish_voice_command_test")
      : Promise.resolve({
          transcript: "PeakFrame, clip that",
          matchedPhrase: "PeakFrame, clip that",
          elapsedMs: 64,
          peakDb: -18.2,
          audioDurationMs: 2100,
          modelId: previewSettings.autoClip.voiceCommandModel,
          modelLabel: PREVIEW_MODEL_META[previewSettings.autoClip.voiceCommandModel]?.name ?? "",
          language: previewSettings.autoClip.voiceCommandLanguage,
          status: "matched",
        }),

  cancelVoiceCommandTest: (): Promise<AutoClipStatus> =>
    isTauriRuntime()
      ? invoke<AutoClipStatus>("cancel_voice_command_test")
      : Promise.resolve(buildPreviewAutoStatus()),

  getModelDownloads: (): Promise<Record<string, ModelDownloadProgress>> =>
    isTauriRuntime()
      ? invoke<Record<string, ModelDownloadProgress>>("get_model_downloads")
      : Promise.resolve({ ...previewDownloads }),

  startModelDownload: (modelId: string, autoSelect = false): Promise<void> => {
    if (isTauriRuntime()) {
      return invoke<void>("start_model_download", { modelId, autoSelect });
    }
    simulatePreviewDownload(modelId, autoSelect);
    return Promise.resolve();
  },

  downloadYamnetModel: (): Promise<string> => {
    if (isTauriRuntime()) return invoke<string>("download_yamnet_model");
    simulatePreviewDownload("yamnet", true);
    return Promise.resolve("yamnet");
  },

  downloadSpeechModel: (modelId?: string): Promise<string> => {
    if (isTauriRuntime()) {
      return invoke<string>("download_speech_model", { modelId: modelId ?? null });
    }
    const target = modelId ?? previewSettings.autoClip.voiceCommandModel;
    simulatePreviewDownload(target, true);
    return Promise.resolve(target);
  },

  listAiModels: (): Promise<AiModelInfo[]> =>
    isTauriRuntime()
      ? invoke<AiModelInfo[]>("list_ai_models")
      : Promise.resolve(buildPreviewAiModels()),

  installAiModel: (modelId: string): Promise<AiModelInfo[]> => {
    if (isTauriRuntime()) return invoke<AiModelInfo[]>("install_ai_model", { modelId });
    simulatePreviewDownload(modelId, true);
    return Promise.resolve(buildPreviewAiModels());
  },

  loadAiModel: (modelId: string): Promise<AiModelInfo[]> => {
    if (isTauriRuntime()) return invoke<AiModelInfo[]>("load_ai_model", { modelId });
    if (modelId === "yamnet") {
      previewYamnetLoaded = true;
    } else {
      previewLoadedSpeechModel = modelId;
      previewSettings = {
        ...previewSettings,
        autoClip: {
          ...previewSettings.autoClip,
          voiceCommandModel: modelId,
        },
      };
    }
    emitPreviewEvent("autoclip:updated");
    return Promise.resolve(buildPreviewAiModels());
  },

  unloadAiModel: (modelId: string): Promise<AiModelInfo[]> => {
    if (isTauriRuntime()) return invoke<AiModelInfo[]>("unload_ai_model", { modelId });
    if (modelId === "yamnet") previewYamnetLoaded = false;
    else previewLoadedSpeechModel = null;
    emitPreviewEvent("autoclip:updated");
    return Promise.resolve(buildPreviewAiModels());
  },

  deleteAiModel: (modelId: string): Promise<AiModelInfo[]> => {
    if (isTauriRuntime()) return invoke<AiModelInfo[]>("delete_ai_model", { modelId });
    previewInstalledModels.delete(modelId);
    if (previewLoadedSpeechModel === modelId) previewLoadedSpeechModel = null;
    if (modelId === "yamnet") previewYamnetLoaded = false;
    emitPreviewEvent("autoclip:updated");
    return Promise.resolve(buildPreviewAiModels());
  },

  simulateAutoTrigger: (label: string) =>
    isTauriRuntime() ? invoke<void>("simulate_auto_trigger", { label }) : Promise.resolve(),
};

export function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) {
    return `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`;
  }
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function formatTimePrecise(secs: number): string {
  const safe = Math.max(0, secs);
  const m = Math.floor(safe / 60);
  const s = Math.floor(safe % 60);
  const tenths = Math.floor((safe % 1) * 10);
  return `${m}:${String(s).padStart(2, "0")}.${tenths}`;
}

export function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const idx = Math.min(units.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)));
  const val = bytes / Math.pow(1024, idx);
  return `${val >= 10 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
}

export function formatDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function previewFilename(template: string, game = "Valorant"): string {
  const now = new Date();
  const yyyy = now.getFullYear();
  const MM = String(now.getMonth() + 1).padStart(2, "0");
  const dd = String(now.getDate()).padStart(2, "0");
  const HH = String(now.getHours()).padStart(2, "0");
  const mm = String(now.getMinutes()).padStart(2, "0");
  const ss = String(now.getSeconds()).padStart(2, "0");
  return (
    template
      .replaceAll("{game}", game)
      .replaceAll("{yyyy-MM-dd}", `${yyyy}-${MM}-${dd}`)
      .replaceAll("{HH-mm-ss}", `${HH}-${mm}-${ss}`)
      .replaceAll("{date}", `${yyyy}-${MM}-${dd}`)
      .replaceAll("{time}", `${HH}-${mm}-${ss}`) + ".mp4"
  );
}

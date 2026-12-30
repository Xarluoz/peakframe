export type AudioMode =
  | "system_and_mic_separate"
  | "system_and_mic_mixed"
  | "system_only"
  | "per_app";

export type NotificationCorner =
  | "top-left"
  | "top-right"
  | "bottom-left"
  | "bottom-right";

export type TrimMode = "lossless_fast" | "accurate_reencode";
export type SaveBehavior = "new_copy" | "overwrite";

export interface HotkeySettings {
  saveClip: string;
  toggleRecording: string;
  addBookmark: string;
}

export interface CaptureSettings {
  durationSeconds: number;
  resolution: string;
  fps: number;
  encoder: string;
  bitrateMbps: number;
  monitorIndex: number;
  autoStartBuffer: boolean;
  audioMode: AudioMode;
  micDevice: string | null;
  outputDevice: string | null;
  systemVolume: number;
  micVolume: number;
  micMuted: boolean;
  targetApp: string | null;
  targetApps: string[];
  hdrToSdr: boolean;
  startWithWindows: boolean;
  startInTray: boolean;
  gamepadComboEnabled: boolean;
  gamepadCombo: string;
}

export interface StorageSettings {
  destinationFolder: string;
  groupByGame: boolean;
  groupLibraryByGame: boolean;
  filenameTemplate: string;
  discordWebhookUrl: string | null;
}

export interface NotificationSettings {
  enabled: boolean;
  position: NotificationCorner;
  monitor: string;
  durationMs: number;
  marginPx: number;
  playSound: boolean;
  soundVolume: number;
}

export interface TrimSettings {
  defaultMode: TrimMode;
  saveBehavior: SaveBehavior;
}

export interface AutoClipSettings {
  enabled: boolean;
  afterRollSecs: number;
  cooldownSecs: number;
  micHypeEnabled: boolean;
  micHypeThresholdDb: number;
  micHypeHoldMs: number;
  micLaughterEnabled: boolean;
  micLaughterConfidence: number;
  voiceCommandEnabled: boolean;
  voiceCommandPhrases: string[];
  voiceCommandModel:
    | "moonshine-base-en"
    | "whisper-small"
    | "moonshine-tiny-en"
    | "whisper-small-en"
    | "whisper-base-en"
    | "whisper-base"
    | string;
  voiceCommandLanguage: "tr" | "en" | "auto" | string;
}

export interface AppSettings {
  hotkeys: HotkeySettings;
  capture: CaptureSettings;
  storage: StorageSettings;
  notifications: NotificationSettings;
  trim: TrimSettings;
  autoClip: AutoClipSettings;
  onboardingCompleted?: boolean;
}

export interface ClipEntry {
  id: string;
  filePath: string;
  thumbnailPath: string | null;
  title: string;
  sourceApp: string | null;
  durationMs: number;
  fileSizeBytes: number;
  width: number;
  height: number;
  fps: number;
  audioTracks: number;
  hasSeparateMicTrack: boolean;
  parentClipId: string | null;
  triggerReason: string | null;
  edited?: boolean;
  bookmarks: number[];
  createdAt: string;
}

export interface CaptureStatus {
  bufferRunning: boolean;
  bufferPaused: boolean;
  manualRecording: boolean;
  manualElapsedSecs: number;
  manualBookmarks: number[];
  activeEncoder: string;
  captureBackend: string;
  bufferSegments: number;
  bufferDurationSecs: number;
  bufferSeconds: number;
  bufferRamMb: number;
  liveFps: number;
  droppedFrames: number;
  lastError: string | null;
  lowDiskWarning: string | null;
  audioStatus: string;
}

export interface MonitorInfo {
  index: number;
  name: string;
  width: number;
  height: number;
  x: number;
  y: number;
  scaleFactor: number;
  isPrimary: boolean;
}

export interface AudioDeviceInfo {
  name: string;
  isDefault: boolean;
  kind: string;
}

export interface RunningAppInfo {
  pid: number;
  processName: string;
  title: string;
}

export interface EncoderInfo {
  id: string;
  label: string;
  available: boolean;
  hardware: boolean;
}

export interface StorageInfo {
  path: string;
  exists: boolean;
  writable: boolean;
  freeBytes: number;
  totalBytes: number;
}

export interface SystemCapabilities {
  ffmpegFound: boolean;
  ffprobeFound: boolean;
  ffmpegVersion: string;
  encoders: EncoderInfo[];
  ddagrabAvailable: boolean;
  monitors: MonitorInfo[];
  inputDevices: AudioDeviceInfo[];
  outputDevices: AudioDeviceInfo[];
  runningApps: RunningAppInfo[];
}

export interface ToastPayload {
  kind: "saved" | "rec_start" | "rec_stop" | "info" | "error";
  title: string;
  subtitle: string;
  durationMs: number;
  playSound: boolean;
  soundVolume: number;
}

export interface AudioTrackInfo {
  index: number;
  label: string;
  kind: "mixed" | "game" | "app" | "mic" | string;
}

export interface AudioMuteSegment {
  startSecs: number;
  endSecs: number;
}

export interface AudioLayerEdit {
  trackIndex: number;
  muted: boolean;
  volume: number;
  mutedSegments: AudioMuteSegment[];
}

export interface FfmpegDownloadProgress {
  stage: "downloading" | "extracting" | "verifying" | string;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
}

export interface TrimRequest {
  clipId: string;
  startSecs: number;
  endSecs: number;
  mode: TrimMode;
  saveBehavior: SaveBehavior;
  muteMicTrack: boolean;
  outputName: string | null;
  verticalCrop?: boolean;
  captionText?: string | null;
  captionPosition?: "bottom" | "top" | "center" | null;
  targetSizeMb?: number | null;
  mutedAudioSegments?: AudioMuteSegment[];
  muteAllAudio?: boolean;
  audioLayerEdits?: AudioLayerEdit[];
}

export interface ClipWaveform {
  peaks: number[];
  durationSecs: number;
}

export interface AutoTriggerLog {
  id: string;
  timestamp: string;
  gameName: string;
  triggerLabel: string;
  detail: string;
  clipId: string | null;
}

export interface AudioPrediction {
  label: string;
  score: number;
}

export interface AiModelInfo {
  id: string;
  name: string;
  kind: "runtime" | "speech" | "laughter" | "legacy" | string;
  languageBadge: string | null;
  runtimeBadge: string | null;
  recommended: boolean;
  description: string;
  expectedSizeLabel: string;
  installed: boolean;
  loaded: boolean;
  active: boolean;
  sizeBytes: number;
  filePath: string;
}

export interface ModelDownloadProgress {
  modelId: string;
  stage: "downloading_runtime" | "extracting" | "downloading" | "loading" | string;
  downloadedBytes: number;
  totalBytes: number;
  percent: number;
}

export interface VoiceTestResult {
  transcript: string;
  matchedPhrase: string | null;
  elapsedMs: number;
  peakDb: number;
  audioDurationMs: number;
  modelId: string;
  modelLabel: string;
  language: string;
  status: "matched" | "no_match" | "no_speech" | string;
}

export interface AutoClipStatus {
  active: boolean;
  micTestActive: boolean;
  voiceTestRecording: boolean;
  micTestError: string | null;
  micLevelDb: number;
  laughterScore: number;
  topAudioClass: string;
  topPredictions: AudioPrediction[];
  yamnetInstalled: boolean;
  yamnetLoaded: boolean;
  speechModelInstalled: boolean;
  speechModelLoaded: boolean;
  installedSpeechModels: string[];
  speechModelId: string;
  speechModelLabel: string;
  speechEngineBackend: string;
  speechError: string | null;
  lastVoiceTranscript: string | null;
  lastVoiceMatchedPhrase: string | null;
  lastVoiceLatencyMs: number | null;
  cooldownRemainingSecs: number;
  pendingAfterRoll: string | null;
  recentTriggers: AutoTriggerLog[];
  activeDownloads?: Record<string, ModelDownloadProgress>;
}

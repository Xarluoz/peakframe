import {
  AlertTriangle,
  Bell,
  Bookmark,
  Circle,
  Download,
  FolderOpen,
  History,
  Play,
  Save,
  Settings,
  Square,
} from "lucide-react";
import { formatBytes, formatDuration } from "../api";
import type {
  AppSettings,
  CaptureStatus,
  FfmpegDownloadProgress,
  StorageInfo,
  SystemCapabilities,
} from "../types";

interface CaptureViewProps {
  settings: AppSettings;
  status: CaptureStatus;
  capabilities: SystemCapabilities | null;
  storage: StorageInfo | null;
  busy: boolean;
  ffmpegInstalling: boolean;
  ffmpegProgress: FfmpegDownloadProgress | null;
  onInstallFfmpeg: () => Promise<void>;
  onStartBuffer: () => void;
  onStopBuffer: () => void;
  onSaveClip: () => void;
  onToggleManual: () => void;
  onAddBookmark: () => void;
  onTestNotification: () => void;
  onOpenFolder: () => void;
  onGoSettings: () => void;
}

const AUDIO_LABELS: Record<string, string> = {
  system_and_mic_separate: "Separate Tracks",
  system_and_mic_mixed: "Mixed",
  system_only: "Game Only",
  per_app: "Per-App",
};

export function CaptureView({
  settings,
  status,
  capabilities,
  storage,
  busy,
  ffmpegInstalling,
  ffmpegProgress,
  onInstallFfmpeg,
  onStartBuffer,
  onStopBuffer,
  onSaveClip,
  onToggleManual,
  onAddBookmark,
  onTestNotification,
  onOpenFolder,
  onGoSettings,
}: CaptureViewProps) {
  return (
    <>
      <div className="page-header">
        <div className="page-title-wrap">
          <h1 className="page-title">Capture</h1>
        </div>
        <div className="toolbar">
          <button className="btn btn-sm" onClick={onTestNotification}>
            <Bell size={13} />
            Test Alert
          </button>
          <button className="btn btn-sm" onClick={onOpenFolder}>
            <FolderOpen size={13} />
            Folder
          </button>
        </div>
      </div>

      <div className="page-scroll">
        <div className="cards-grid">
          {capabilities && !capabilities.ffmpegFound && (
            <div className="card-full alert-box alert-box-action">
              <div className="alert-box-row">
                <span className="toolbar" style={{ gap: 8 }}>
                  <AlertTriangle size={15} />
                  <span>FFmpeg is not installed.</span>
                </span>
                <button
                  className="btn btn-sm btn-primary"
                  disabled={ffmpegInstalling}
                  onClick={onInstallFfmpeg}
                >
                  <Download size={13} />
                  {ffmpegInstalling
                    ? ffmpegProgress?.stage === "extracting"
                      ? "Extracting..."
                      : ffmpegProgress?.stage === "verifying"
                        ? "Verifying..."
                        : `Installing ${ffmpegProgress?.percent ?? 0}%`
                    : "Install FFmpeg"}
                </button>
              </div>
              {ffmpegInstalling && ffmpegProgress && (
                <div className="download-progress-track">
                  <div
                    className="download-progress-fill"
                    style={{ width: `${ffmpegProgress.percent}%` }}
                  />
                </div>
              )}
            </div>
          )}

          {status.lowDiskWarning && (
            <div className="card-full alert-box">
              <AlertTriangle size={15} />
              {status.lowDiskWarning}
            </div>
          )}

          {status.lastError && (
            <div className="card-full alert-box">
              <AlertTriangle size={15} />
              {status.lastError}
            </div>
          )}

          {/* Replay Buffer Card */}
          <div className="card">
            <div className="card-header">
              <h2 className="card-title">
                <History size={16} color="#a78bfa" />
                Replay Buffer
              </h2>
              <span className={`pill ${status.bufferRunning ? "pill-live" : ""}`}>
                {status.bufferRunning ? "Active" : "Idle"}
              </span>
            </div>

            <div className="card-sub tnum">
              <span>Last {settings.capture.durationSeconds}s in RAM</span>
              <span>·</span>
              <span className="kbd">{settings.hotkeys.saveClip}</span>
            </div>

            <div className="toolbar">
              {status.bufferRunning ? (
                <>
                  <button className="btn btn-primary" disabled={busy} onClick={onSaveClip}>
                    <Save size={14} />
                    Save Clip
                  </button>
                  <button className="btn btn-danger" disabled={busy} onClick={onStopBuffer}>
                    <Square size={13} />
                    Stop
                  </button>
                </>
              ) : (
                <button className="btn btn-primary" disabled={busy} onClick={onStartBuffer}>
                  <Play size={14} fill="currentColor" />
                  Start Buffer
                </button>
              )}
            </div>

            {status.bufferRunning && (
              <div className="telemetry-strip">
                <span className="pill">
                  {status.liveFps > 0 ? `${status.liveFps.toFixed(0)} FPS` : "..."}
                </span>
                <span className="pill">{status.droppedFrames} dropped</span>
                <span className="pill">
                  {status.bufferSeconds.toFixed(0)}s · {status.bufferRamMb.toFixed(0)} MB
                </span>
              </div>
            )}
          </div>

          {/* Manual Recording Card */}
          <div className="card">
            <div className="card-header">
              <h2 className="card-title">
                <Circle
                  size={14}
                  color={status.manualRecording ? "#ef4444" : "#64748b"}
                  fill={status.manualRecording ? "#ef4444" : "none"}
                />
                Recording
              </h2>
              <span className={`pill ${status.manualRecording ? "pill-danger" : ""}`}>
                {status.manualRecording
                  ? `REC ${formatDuration(status.manualElapsedSecs * 1000)}`
                  : "Standby"}
              </span>
            </div>

            <div className="card-sub">
              <span className="kbd">{settings.hotkeys.toggleRecording}</span>
              <span>record</span>
              <span>·</span>
              <span className="kbd">{settings.hotkeys.addBookmark}</span>
              <span>bookmark</span>
            </div>

            <div className="toolbar">
              <button
                className={`btn ${status.manualRecording ? "btn-danger-solid" : "btn-primary"}`}
                disabled={busy}
                onClick={onToggleManual}
              >
                {status.manualRecording ? (
                  <>
                    <Square size={13} fill="currentColor" />
                    Stop & Save
                  </>
                ) : (
                  <>
                    <Circle size={12} fill="currentColor" />
                    Record
                  </>
                )}
              </button>
              {status.manualRecording && (
                <button className="btn" onClick={onAddBookmark}>
                  <Bookmark size={14} color="#f59e0b" />
                  Bookmark
                </button>
              )}
            </div>

            {status.manualRecording && status.manualBookmarks.length > 0 && (
              <div className="telemetry-strip">
                {status.manualBookmarks.map((s, i) => (
                  <span key={`${s}-${i}`} className="pill pill-amber">
                    {formatDuration(s * 1000)}
                  </span>
                ))}
              </div>
            )}
          </div>

          {/* Setup Summary */}
          <div className="card card-full">
            <div className="card-header">
              <h2 className="card-title">Setup</h2>
              <button className="btn btn-sm btn-ghost" onClick={onGoSettings}>
                <Settings size={13} />
                Configure
              </button>
            </div>

            <div className="stat-grid">
              <div className="stat-box">
                <div className="stat-label">Encoder</div>
                <div className="stat-value">{status.activeEncoder}</div>
              </div>
              <div className="stat-box">
                <div className="stat-label">Video</div>
                <div className="stat-value">
                  {settings.capture.resolution === "source"
                    ? "Native"
                    : settings.capture.resolution}{" "}
                  · {settings.capture.fps} FPS · {settings.capture.bitrateMbps}M
                </div>
              </div>
              <div className="stat-box">
                <div className="stat-label">Audio</div>
                <div className="stat-value">
                  {AUDIO_LABELS[settings.capture.audioMode] ?? settings.capture.audioMode}
                </div>
              </div>
              <div className="stat-box">
                <div className="stat-label">Free Space</div>
                <div className="stat-value">
                  {storage ? formatBytes(storage.freeBytes) : "—"}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </>
  );
}

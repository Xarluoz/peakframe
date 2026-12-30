import { useEffect, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  Bell,
  Check,
  Cpu,
  Download,
  FolderOpen,
  Power,
  RefreshCw,
  RotateCcw,
  Save,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import { formatBytes, previewFilename } from "../api";
import type {
  AiModelInfo,
  AppSettings,
  AudioMode,
  FfmpegDownloadProgress,
  ModelDownloadProgress,
  NotificationCorner,
  StorageInfo,
  SystemCapabilities,
} from "../types";

interface SettingsViewProps {
  settings: AppSettings;
  capabilities: SystemCapabilities | null;
  storage: StorageInfo | null;
  aiModels: AiModelInfo[];
  modelDownloads: Record<string, ModelDownloadProgress>;
  ffmpegInstalling: boolean;
  ffmpegProgress: FfmpegDownloadProgress | null;
  onInstallFfmpeg: () => Promise<void>;
  onSave: (next: AppSettings) => Promise<void>;
  onInspectStorage: (path: string) => void;
  onRefreshApps: () => void;
  onRefreshAiModels: () => void;
  onInstallAiModel: (modelId: string) => Promise<void>;
  onLoadAiModel: (modelId: string) => Promise<void>;
  onUnloadAiModel: (modelId: string) => Promise<void>;
  onDeleteAiModel: (modelId: string) => Promise<void>;
  onTestNotification: () => void;
  onOpenWelcome: () => void;
}

type SettingsTab = "hotkeys" | "capture" | "audio" | "storage" | "notifications" | "models";

const DURATION_PRESETS = [15, 30, 60, 120, 300];
const TEMPLATE_TOKENS = ["{game}", "{yyyy-MM-dd}", "{HH-mm-ss}"];

function formatKeyCombo(e: KeyboardEvent): string | null {
  const key = e.key;
  if (["Control", "Alt", "Shift", "Meta"].includes(key)) return null;
  const parts: string[] = [];
  if (e.ctrlKey) parts.push("Ctrl");
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");
  if (e.metaKey) parts.push("Super");
  const mainKey = key.length === 1 ? key.toUpperCase() : key.replace("Arrow", "");
  parts.push(mainKey);
  return parts.join("+");
}

function Toggle({
  label,
  sub,
  checked,
  onChange,
}: {
  label: string;
  sub?: string;
  checked: boolean;
  onChange: (val: boolean) => void;
}) {
  return (
    <div className="toggle-row">
      <div>
        <div className="toggle-label">{label}</div>
        {sub && <div className="toggle-sub">{sub}</div>}
      </div>
      <button
        type="button"
        className={`switch ${checked ? "on" : ""}`}
        onClick={() => onChange(!checked)}
        aria-pressed={checked}
      >
        <span className="switch-knob" />
      </button>
    </div>
  );
}

export function SettingsView({
  settings,
  capabilities,
  storage,
  aiModels,
  modelDownloads,
  ffmpegInstalling,
  ffmpegProgress,
  onInstallFfmpeg,
  onSave,
  onInspectStorage,
  onRefreshApps,
  onRefreshAiModels,
  onInstallAiModel,
  onLoadAiModel,
  onUnloadAiModel,
  onDeleteAiModel,
  onTestNotification,
  onOpenWelcome,
}: SettingsViewProps) {
  const [tab, setTab] = useState<SettingsTab>("hotkeys");
  const [draft, setDraft] = useState<AppSettings>(settings);
  const [saving, setSaving] = useState(false);
  const [busyModelId, setBusyModelId] = useState<string | null>(null);
  const [recordingKey, setRecordingKey] = useState<
    "saveClip" | "toggleRecording" | "addBookmark" | null
  >(null);

  useEffect(() => {
    setDraft(settings);
  }, [settings]);

  const runModelAction = async (modelId: string, action: () => Promise<void>) => {
    setBusyModelId(modelId);
    try {
      await action();
    } finally {
      setBusyModelId(null);
    }
  };

  const totalModelsBytes = aiModels.reduce((sum, m) => sum + (m.sizeBytes || 0), 0);
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings);

  const update = <K extends Exclude<keyof AppSettings, "onboardingCompleted">>(
    section: K,
    patch: Partial<AppSettings[K]>,
  ) => {
    setDraft((prev) => ({
      ...prev,
      [section]: { ...prev[section], ...patch },
    }));
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSave(draft);
      onInspectStorage(draft.storage.destinationFolder);
    } finally {
      setSaving(false);
    }
  };

  const handleBrowseFolder = async () => {
    const selected = await open({
      directory: true,
      multiple: false,
      defaultPath: draft.storage.destinationFolder || undefined,
      title: "Select Clips Folder",
    });
    if (typeof selected === "string" && selected.trim()) {
      update("storage", { destinationFolder: selected });
      onInspectStorage(selected);
    }
  };

  const handleRecordKey = (target: "saveClip" | "toggleRecording" | "addBookmark") => {
    setRecordingKey(target);
    const listener = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingKey(null);
        window.removeEventListener("keydown", listener, true);
        return;
      }
      const combo = formatKeyCombo(e);
      if (combo) {
        update("hotkeys", { [target]: combo });
        setRecordingKey(null);
        window.removeEventListener("keydown", listener, true);
      }
    };
    window.addEventListener("keydown", listener, true);
  };

  const AUDIO_MODES: { id: AudioMode; title: string; desc: string }[] = [
    { id: "system_and_mic_separate", title: "Separate Tracks", desc: "Mixed + Game + Mic" },
    { id: "system_and_mic_mixed", title: "Mixed", desc: "Single stereo track" },
    { id: "system_only", title: "Game Only", desc: "No microphone" },
    { id: "per_app", title: "Per-App", desc: "Separate tracks per app" },
  ];

  const CORNERS: { id: NotificationCorner; label: string }[] = [
    { id: "top-left", label: "Top Left" },
    { id: "top-right", label: "Top Right" },
    { id: "bottom-left", label: "Bottom Left" },
    { id: "bottom-right", label: "Bottom Right" },
  ];

  return (
    <>
      <div className="page-header">
        <div className="page-title-wrap">
          <h1 className="page-title">Settings</h1>
        </div>
        <div className="toolbar">
          <button
            className="btn btn-sm btn-ghost"
            onClick={onOpenWelcome}
            title="Open Welcome & Quick Setup"
          >
            <Sparkles size={13} />
            Quick Setup
          </button>
          {dirty && (
            <button className="btn btn-sm" onClick={() => setDraft(settings)}>
              <RotateCcw size={13} />
              Revert
            </button>
          )}
          <button
            className="btn btn-sm btn-primary"
            disabled={!dirty || saving}
            onClick={handleSave}
          >
            <Save size={13} />
            {saving ? "Saving..." : "Save"}
          </button>
        </div>
      </div>

      <div className="settings-tabs">
        {(
          [
            ["hotkeys", "Hotkeys"],
            ["capture", "Video"],
            ["audio", "Audio"],
            ["storage", "Storage"],
            ["notifications", "Alerts"],
            ["models", "AI Models"],
          ] as [SettingsTab, string][]
        ).map(([id, label]) => (
          <button
            key={id}
            className={`tab-btn ${tab === id ? "active" : ""}`}
            onClick={() => {
              setTab(id);
              if (id === "models") onRefreshAiModels();
            }}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="page-scroll">
        <div className="form-stack">
          {tab === "hotkeys" && (
            <>
              {(
                [
                  ["saveClip", "Save Clip", "Alt+F10"],
                  ["toggleRecording", "Record Toggle", "Alt+F9"],
                  ["addBookmark", "Bookmark", "Alt+F8"],
                ] as const
              ).map(([key, label, def]) => (
                <div
                  key={key}
                  className={`hotkey-row ${recordingKey === key ? "recording" : ""}`}
                >
                  <div className="toggle-label">{label}</div>
                  <div className="toolbar">
                    <span className="kbd">
                      {recordingKey === key ? "Press keys..." : draft.hotkeys[key]}
                    </span>
                    <button className="btn btn-sm" onClick={() => handleRecordKey(key)}>
                      Bind
                    </button>
                    <button
                      className="btn btn-sm btn-ghost"
                      onClick={() => update("hotkeys", { [key]: def })}
                    >
                      Reset
                    </button>
                  </div>
                </div>
              ))}

              <Toggle
                label="Gamepad Combo"
                sub="Save clips from Xbox / XInput controller"
                checked={draft.capture.gamepadComboEnabled}
                onChange={(v) => update("capture", { gamepadComboEnabled: v })}
              />

              {draft.capture.gamepadComboEnabled && (
                <div className="field">
                  <label>Button Combo</label>
                  <select
                    className="select"
                    value={draft.capture.gamepadCombo}
                    onChange={(e) => update("capture", { gamepadCombo: e.target.value })}
                  >
                    <option value="LB+RB+Back">LB + RB + View</option>
                    <option value="LB+RB+Start">LB + RB + Menu</option>
                    <option value="LT+RT+Back">LT + RT + View</option>
                    <option value="L3+R3">L3 + R3</option>
                  </select>
                </div>
              )}
            </>
          )}

          {tab === "capture" && (
            <>
              {capabilities && !capabilities.ffmpegFound && (
                <div className="alert-box alert-box-action">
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

              <div className="field">
                <label>
                  <span>Clip Length</span>
                  <span className="tnum">{draft.capture.durationSeconds}s</span>
                </label>
                <div className="chip-row">
                  {DURATION_PRESETS.map((s) => (
                    <button
                      key={s}
                      className={`chip ${draft.capture.durationSeconds === s ? "active" : ""}`}
                      onClick={() => update("capture", { durationSeconds: s })}
                    >
                      {s >= 60 ? `${s / 60}m` : `${s}s`}
                    </button>
                  ))}
                  <input
                    className="input input-sm tnum"
                    type="number"
                    min={5}
                    max={600}
                    style={{ width: 80 }}
                    value={draft.capture.durationSeconds}
                    onChange={(e) =>
                      update("capture", {
                        durationSeconds: Math.max(5, Math.min(600, Number(e.target.value) || 30)),
                      })
                    }
                  />
                </div>
              </div>

              <div className="field-row">
                <div className="field">
                  <label>Display</label>
                  <select
                    className="select"
                    value={draft.capture.monitorIndex}
                    onChange={(e) => update("capture", { monitorIndex: Number(e.target.value) })}
                  >
                    {(
                      capabilities?.monitors ?? [
                        {
                          index: 0,
                          name: "Primary",
                          width: 1920,
                          height: 1080,
                          isPrimary: true,
                          scaleFactor: 1,
                        },
                      ]
                    ).map((m) => (
                      <option key={m.index} value={m.index}>
                        Display {m.index + 1} · {m.width}×{m.height}
                        {m.isPrimary ? " (Primary)" : ""}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="field">
                  <label>Encoder</label>
                  <select
                    className="select"
                    value={draft.capture.encoder}
                    onChange={(e) => update("capture", { encoder: e.target.value })}
                  >
                    <option value="auto">Auto (GPU)</option>
                    {capabilities?.encoders.map((enc) => (
                      <option key={enc.id} value={enc.id} disabled={!enc.available}>
                        {enc.label}
                      </option>
                    ))}
                  </select>
                </div>
              </div>

              <div className="field-row">
                <div className="field">
                  <label>Resolution</label>
                  <select
                    className="select"
                    value={draft.capture.resolution}
                    onChange={(e) => update("capture", { resolution: e.target.value })}
                  >
                    <option value="source">Native</option>
                    <option value="1440p">1440p</option>
                    <option value="1080p">1080p</option>
                    <option value="720p">720p</option>
                  </select>
                </div>

                <div className="field">
                  <label>FPS</label>
                  <select
                    className="select"
                    value={draft.capture.fps}
                    onChange={(e) => update("capture", { fps: Number(e.target.value) })}
                  >
                    <option value={30}>30 FPS</option>
                    <option value={60}>60 FPS</option>
                    <option value={120}>120 FPS</option>
                  </select>
                </div>
              </div>

              <div className="field">
                <label>
                  <span>Bitrate</span>
                  <span className="tnum">
                    {draft.capture.bitrateMbps} Mbps · ~
                    {Math.max(
                      1,
                      Math.round((draft.capture.bitrateMbps * draft.capture.durationSeconds) / 8)
                    )}{" "}
                    MB / {draft.capture.durationSeconds}s
                  </span>
                </label>
                <input
                  className="range-input"
                  type="range"
                  min={4}
                  max={80}
                  step={2}
                  value={draft.capture.bitrateMbps}
                  onChange={(e) => update("capture", { bitrateMbps: Number(e.target.value) })}
                />
                <span className="field-hint">
                  Higher = sharper video and larger files. Recommended: 16–24 Mbps for 1080p60,
                  30–45 Mbps for 1440p60.
                </span>
              </div>

              <Toggle
                label="HDR → SDR Tone Mapping"
                checked={draft.capture.hdrToSdr}
                onChange={(v) => update("capture", { hdrToSdr: v })}
              />

              <Toggle
                label="Auto-Start Buffer"
                checked={draft.capture.autoStartBuffer}
                onChange={(v) => update("capture", { autoStartBuffer: v })}
              />

              <Toggle
                label="Launch with Windows"
                checked={draft.capture.startWithWindows}
                onChange={(v) => update("capture", { startWithWindows: v })}
              />

              <div
                className={`engine-collapse ${draft.capture.startWithWindows ? "open" : ""}`}
                aria-hidden={!draft.capture.startWithWindows}
              >
                <div className="engine-collapse-inner" style={{ paddingTop: 0 }}>
                  <div className="sub-setting-rail">
                    <Toggle
                      label="Launch in system tray"
                      sub="Start minimized in the tray on Windows boot"
                      checked={draft.capture.startInTray}
                      onChange={(v) => update("capture", { startInTray: v })}
                    />
                  </div>
                </div>
              </div>
            </>
          )}

          {tab === "audio" && (
            <>
              <div className="field">
                <label>Mode</label>
                <div className="audio-mode-grid">
                  {AUDIO_MODES.map((m) => (
                    <button
                      key={m.id}
                      type="button"
                      className={`mode-card ${draft.capture.audioMode === m.id ? "active" : ""}`}
                      onClick={() => update("capture", { audioMode: m.id })}
                    >
                      <span className="mode-card-title">{m.title}</span>
                      <span className="mode-card-desc">{m.desc}</span>
                    </button>
                  ))}
                </div>
              </div>

              {draft.capture.audioMode === "per_app" && (() => {
                const selectedApps = draft.capture.targetApps ?? [];
                const isSelected = (proc: string) =>
                  selectedApps.some((a) => a.toLowerCase() === proc.toLowerCase());
                const toggleApp = (proc: string) => {
                  const next = isSelected(proc)
                    ? selectedApps.filter((a) => a.toLowerCase() !== proc.toLowerCase())
                    : [...selectedApps, proc];
                  update("capture", {
                    targetApps: next,
                    targetApp: next[0] ?? null,
                  });
                };

                const running = capabilities?.runningApps ?? [];
                const uniqueRunning = running.filter(
                  (app, idx, arr) =>
                    arr.findIndex(
                      (x) => x.processName.toLowerCase() === app.processName.toLowerCase()
                    ) === idx
                );

                return (
                  <div className="field">
                    <label>
                      <span>Target Applications</span>
                      <div className="toolbar" style={{ gap: 6 }}>
                        <span className="pill">
                          {selectedApps.length === 0
                            ? "Active window"
                            : `${selectedApps.length} selected`}
                        </span>
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost btn-icon"
                          onClick={onRefreshApps}
                          title="Refresh running apps"
                        >
                          <RefreshCw size={12} />
                        </button>
                      </div>
                    </label>

                    {selectedApps.length > 0 && (
                      <div className="phrase-list">
                        {selectedApps.map((proc) => {
                          const match = uniqueRunning.find(
                            (r) => r.processName.toLowerCase() === proc.toLowerCase()
                          );
                          const display =
                            proc === "__foreground__"
                              ? "Active Window"
                              : match?.title || proc.replace(/\.exe$/i, "");
                          return (
                            <span key={proc} className="phrase-chip">
                              {display}
                              <button
                                type="button"
                                className="phrase-chip-x"
                                onClick={() => toggleApp(proc)}
                                aria-label={`Remove ${display}`}
                              >
                                <X size={11} />
                              </button>
                            </span>
                          );
                        })}
                      </div>
                    )}

                    <div className="multi-app-list">
                      <button
                        type="button"
                        className={`multi-app-row ${isSelected("__foreground__") ? "checked" : ""}`}
                        onClick={() => toggleApp("__foreground__")}
                      >
                        <span
                          className={`onboard-checkbox ${isSelected("__foreground__") ? "checked" : ""}`}
                        >
                          {isSelected("__foreground__") && <Check size={11} strokeWidth={3} />}
                        </span>
                        <span className="multi-app-title">Active Foreground Window</span>
                        <span className="multi-app-proc">Auto</span>
                      </button>

                      {uniqueRunning.map((app) => {
                        const active = isSelected(app.processName);
                        return (
                          <button
                            key={`${app.pid}-${app.processName}`}
                            type="button"
                            className={`multi-app-row ${active ? "checked" : ""}`}
                            onClick={() => toggleApp(app.processName)}
                          >
                            <span className={`onboard-checkbox ${active ? "checked" : ""}`}>
                              {active && <Check size={11} strokeWidth={3} />}
                            </span>
                            <span className="multi-app-title">{app.title}</span>
                            <span className="multi-app-proc">{app.processName}</span>
                          </button>
                        );
                      })}
                    </div>
                  </div>
                );
              })()}

              <div className="field-row">
                <div className="field">
                  <label>Output Device</label>
                  <select
                    className="select"
                    value={draft.capture.outputDevice ?? ""}
                    onChange={(e) => update("capture", { outputDevice: e.target.value || null })}
                  >
                    <option value="">Default</option>
                    {capabilities?.outputDevices.map((d) => (
                      <option key={d.name} value={d.name}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                </div>

                <div className="field">
                  <label>Microphone</label>
                  <select
                    className="select"
                    value={draft.capture.micDevice ?? ""}
                    onChange={(e) => update("capture", { micDevice: e.target.value || null })}
                  >
                    <option value="">Default</option>
                    {capabilities?.inputDevices.map((d) => (
                      <option key={d.name} value={d.name}>
                        {d.name}
                      </option>
                    ))}
                  </select>
                </div>
              </div>

              <div className="field-row">
                <div className="field">
                  <label>
                    <span>System Volume</span>
                    <span className="tnum">{Math.round(draft.capture.systemVolume * 100)}%</span>
                  </label>
                  <input
                    className="range-input"
                    type="range"
                    min={0}
                    max={2}
                    step={0.05}
                    value={draft.capture.systemVolume}
                    onChange={(e) => update("capture", { systemVolume: Number(e.target.value) })}
                  />
                </div>
                <div className="field">
                  <label>
                    <span>Mic Volume</span>
                    <span className="tnum">{Math.round(draft.capture.micVolume * 100)}%</span>
                  </label>
                  <input
                    className="range-input"
                    type="range"
                    min={0}
                    max={2}
                    step={0.05}
                    value={draft.capture.micVolume}
                    onChange={(e) => update("capture", { micVolume: Number(e.target.value) })}
                  />
                </div>
              </div>

              <Toggle
                label="Mute Microphone"
                checked={draft.capture.micMuted}
                onChange={(v) => update("capture", { micMuted: v })}
              />
            </>
          )}

          {tab === "storage" && (
            <>
              <div className="field">
                <label>
                  <span>Clips Folder</span>
                  {storage && (
                    <span className="tnum">
                      {formatBytes(storage.freeBytes)} free
                    </span>
                  )}
                </label>
                <div className="toolbar">
                  <input
                    className="input"
                    style={{ flex: 1 }}
                    value={draft.storage.destinationFolder}
                    onChange={(e) => update("storage", { destinationFolder: e.target.value })}
                  />
                  <button className="btn" onClick={handleBrowseFolder}>
                    <FolderOpen size={14} />
                    Browse
                  </button>
                </div>
              </div>

              <div className="field">
                <label>
                  <span>Filename</span>
                  <span className="field-hint">{previewFilename(draft.storage.filenameTemplate)}</span>
                </label>
                <input
                  className="input"
                  value={draft.storage.filenameTemplate}
                  onChange={(e) => update("storage", { filenameTemplate: e.target.value })}
                />
                <div className="chip-row">
                  {TEMPLATE_TOKENS.map((tok) => (
                    <button
                      key={tok}
                      className="chip"
                      onClick={() =>
                        update("storage", {
                          filenameTemplate: `${draft.storage.filenameTemplate}_${tok}`,
                        })
                      }
                    >
                      + {tok}
                    </button>
                  ))}
                </div>
              </div>

              <div className="field">
                <label>Discord Webhook</label>
                <input
                  className="input"
                  type="password"
                  placeholder="https://discord.com/api/webhooks/..."
                  value={draft.storage.discordWebhookUrl ?? ""}
                  onChange={(e) =>
                    update("storage", {
                      discordWebhookUrl: e.target.value.trim() ? e.target.value : null,
                    })
                  }
                />
              </div>

              <Toggle
                label="Game Subfolders on Disk"
                checked={draft.storage.groupByGame}
                onChange={(v) => update("storage", { groupByGame: v })}
              />

              <div className="field-row">
                <div className="field">
                  <label>Default Trim Mode</label>
                  <select
                    className="select"
                    value={draft.trim.defaultMode}
                    onChange={(e) =>
                      update("trim", {
                        defaultMode: e.target.value as AppSettings["trim"]["defaultMode"],
                      })
                    }
                  >
                    <option value="lossless_fast">Fast Lossless</option>
                    <option value="accurate_reencode">Accurate</option>
                  </select>
                </div>
                <div className="field">
                  <label>Default Save</label>
                  <select
                    className="select"
                    value={draft.trim.saveBehavior}
                    onChange={(e) =>
                      update("trim", {
                        saveBehavior: e.target.value as AppSettings["trim"]["saveBehavior"],
                      })
                    }
                  >
                    <option value="new_copy">New Copy</option>
                    <option value="overwrite">Overwrite</option>
                  </select>
                </div>
              </div>
            </>
          )}

          {tab === "notifications" && (
            <>
              <Toggle
                label="Capture Toast"
                checked={draft.notifications.enabled}
                onChange={(v) => update("notifications", { enabled: v })}
              />

              <div className="field">
                <label>Corner</label>
                <div className="monitor-picker">
                  <div className="monitor-center-label">Screen</div>
                  {CORNERS.map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      className={`corner-btn ${c.id} ${draft.notifications.position === c.id ? "active" : ""}`}
                      onClick={() => update("notifications", { position: c.id })}
                    >
                      {c.label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="field-row">
                <div className="field">
                  <label>Monitor</label>
                  <select
                    className="select"
                    value={draft.notifications.monitor}
                    onChange={(e) => update("notifications", { monitor: e.target.value })}
                  >
                    <option value="captured">Capture Monitor</option>
                    <option value="primary">Primary Monitor</option>
                    {capabilities?.monitors.map((m) => (
                      <option key={m.index} value={String(m.index)}>
                        Display {m.index + 1} · {m.width}×{m.height}
                      </option>
                    ))}
                  </select>
                </div>
                <div className="field">
                  <label>
                    <span>Duration</span>
                    <span className="tnum">
                      {(draft.notifications.durationMs / 1000).toFixed(1)}s
                    </span>
                  </label>
                  <input
                    className="range-input"
                    type="range"
                    min={1500}
                    max={8000}
                    step={500}
                    value={draft.notifications.durationMs}
                    onChange={(e) =>
                      update("notifications", { durationMs: Number(e.target.value) })
                    }
                  />
                </div>
              </div>

              <div className="field-row">
                <div className="field">
                  <label>
                    <span>Margin</span>
                    <span className="tnum">{draft.notifications.marginPx} px</span>
                  </label>
                  <input
                    className="range-input"
                    type="range"
                    min={0}
                    max={80}
                    step={4}
                    value={draft.notifications.marginPx}
                    onChange={(e) => update("notifications", { marginPx: Number(e.target.value) })}
                  />
                </div>
                <div className="field">
                  <label>
                    <span>Chime Volume</span>
                    <span className="tnum">
                      {Math.round(draft.notifications.soundVolume * 100)}%
                    </span>
                  </label>
                  <input
                    className="range-input"
                    type="range"
                    min={0}
                    max={1}
                    step={0.05}
                    value={draft.notifications.soundVolume}
                    onChange={(e) =>
                      update("notifications", { soundVolume: Number(e.target.value) })
                    }
                  />
                </div>
              </div>

              <Toggle
                label="Capture Sound"
                checked={draft.notifications.playSound}
                onChange={(v) => update("notifications", { playSound: v })}
              />

              <div>
                <button className="btn btn-sm" onClick={onTestNotification}>
                  <Bell size={13} />
                  Preview Alert
                </button>
              </div>
            </>
          )}

          {tab === "models" && (
            <>
              <div className="card-header">
                <div className="toggle-label tnum">
                  Local Models · {formatBytes(totalModelsBytes)}
                </div>
                <button className="btn btn-sm btn-ghost" onClick={onRefreshAiModels}>
                  <RefreshCw size={13} />
                  Refresh
                </button>
              </div>

              <div className="list-stack">
                {aiModels.map((m) => {
                  const isBusy = busyModelId === m.id;
                  const dl = modelDownloads[m.id] ?? null;
                  const canLoad =
                    m.installed &&
                    !m.loaded &&
                    !dl &&
                    (m.kind === "speech" || m.kind === "laughter");
                  const canUnload =
                    m.loaded &&
                    (m.kind === "speech" || m.kind === "laughter" || m.kind === "runtime");
                  return (
                    <div key={m.id} className="row-card">
                      <div className="row-card-top">
                        <div className="toolbar toolbar-wrap" style={{ gap: 8 }}>
                          <span style={{ fontWeight: 600, fontSize: 13.5 }}>{m.name}</span>
                          {m.recommended && (
                            <span className="pill pill-live">
                              <Sparkles size={10} />
                              Recommended
                            </span>
                          )}
                          {m.languageBadge && (
                            <span className="pill pill-accent">{m.languageBadge}</span>
                          )}
                          {m.runtimeBadge && <span className="pill">{m.runtimeBadge}</span>}
                          {dl ? (
                            <span className="pill pill-accent tnum">
                              Downloading {dl.percent}%
                            </span>
                          ) : m.loaded ? (
                            <span className="pill pill-live">Loaded</span>
                          ) : m.installed ? (
                            <span className="pill">Installed</span>
                          ) : (
                            <span className="pill">Not installed</span>
                          )}
                          <span className="pill">
                            {m.installed && m.sizeBytes > 0
                              ? formatBytes(m.sizeBytes)
                              : m.expectedSizeLabel}
                          </span>
                        </div>

                        <div className="toolbar">
                          {!m.installed && !dl && m.kind !== "legacy" && (
                            <button
                              className="btn btn-sm btn-primary"
                              disabled={busyModelId !== null}
                              onClick={() => runModelAction(m.id, () => onInstallAiModel(m.id))}
                            >
                              <Download size={13} />
                              {isBusy ? "..." : "Download"}
                            </button>
                          )}

                          {canLoad && (
                            <button
                              className="btn btn-sm btn-primary"
                              disabled={busyModelId !== null}
                              onClick={() => runModelAction(m.id, () => onLoadAiModel(m.id))}
                            >
                              <Cpu size={13} />
                              {isBusy ? "..." : "Load"}
                            </button>
                          )}

                          {canUnload && (
                            <button
                              className="btn btn-sm"
                              disabled={busyModelId !== null}
                              onClick={() => runModelAction(m.id, () => onUnloadAiModel(m.id))}
                            >
                              <Power size={13} />
                              {isBusy ? "..." : "Unload"}
                            </button>
                          )}

                          {m.installed && !dl && (
                            <button
                              className="btn btn-sm btn-danger btn-icon"
                              disabled={busyModelId !== null}
                              onClick={() => runModelAction(m.id, () => onDeleteAiModel(m.id))}
                              title="Delete"
                            >
                              <Trash2 size={13} />
                            </button>
                          )}
                        </div>
                      </div>
                      {dl && (
                        <div className="download-progress-card">
                          <div className="download-progress-top">
                            <span className="download-progress-name">
                              {dl.stage === "downloading_runtime"
                                ? "Downloading runtime..."
                                : dl.stage === "extracting"
                                  ? "Extracting runtime..."
                                  : dl.stage === "loading"
                                    ? "Loading model..."
                                    : "Downloading weights..."}
                            </span>
                            <span className="download-progress-meta tnum">
                              {dl.totalBytes > 1024
                                ? `${formatBytes(dl.downloadedBytes)} / ${formatBytes(dl.totalBytes)} · `
                                : ""}
                              <strong>{dl.percent}%</strong>
                            </span>
                          </div>
                          <div className="download-progress-track">
                            <div
                              className="download-progress-fill"
                              style={{ width: `${dl.percent}%` }}
                            />
                          </div>
                        </div>
                      )}
                      {m.description && <div className="model-desc">{m.description}</div>}
                    </div>
                  );
                })}
              </div>
            </>
          )}
        </div>
      </div>
    </>
  );
}

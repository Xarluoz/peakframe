import { useEffect, useState } from "react";
import {
  ArrowLeft,
  ArrowRight,
  Check,
  Clapperboard,
  Download,
  Keyboard,
  MessageSquareQuote,
  Mic,
  Monitor,
  RotateCcw,
  Sparkles,
  Volume2,
} from "lucide-react";
import { formatBytes } from "../api";
import type {
  AppSettings,
  ModelDownloadProgress,
  SystemCapabilities,
} from "../types";

interface WelcomeSetupViewProps {
  settings: AppSettings;
  capabilities: SystemCapabilities | null;
  installedSpeechModels: string[];
  modelDownloads: Record<string, ModelDownloadProgress>;
  onStartModelDownload: (modelId: string, autoSelect?: boolean) => Promise<void>;
  onFinish: (nextSettings: AppSettings) => Promise<void>;
}

const TOTAL_STEPS = 4;

const CLIP_LENGTHS = [
  { secs: 15, label: "15s" },
  { secs: 30, label: "30s" },
  { secs: 60, label: "60s" },
  { secs: 120, label: "2m" },
];

const HOTKEY_ROWS: {
  key: "saveClip" | "toggleRecording" | "addBookmark";
  label: string;
  desc: string;
  defaultVal: string;
}[] = [
  {
    key: "saveClip",
    label: "Save Clip",
    desc: "Save the instant replay buffer to disk",
    defaultVal: "Alt+F10",
  },
  {
    key: "toggleRecording",
    label: "Record Toggle",
    desc: "Start or stop manual continuous recording",
    defaultVal: "Alt+F9",
  },
  {
    key: "addBookmark",
    label: "Add Bookmark",
    desc: "Mark a highlight timestamp while recording",
    defaultVal: "Alt+F8",
  },
];

const ONBOARDING_MODELS: {
  id: string;
  name: string;
  tag: string;
  size: string;
  recommended?: boolean;
}[] = [
  {
    id: "whisper-base-en",
    name: "Whisper Base EN",
    tag: "Fast & Lightweight EN · 57 MB",
    size: "57 MB",
    recommended: true,
  },
  {
    id: "whisper-small",
    name: "Whisper Small",
    tag: "Multilingual TR/EN · 181 MB",
    size: "181 MB",
    recommended: true,
  },
  {
    id: "moonshine-tiny-en",
    name: "Moonshine Tiny",
    tag: "Ultra-Fast · 118 MB",
    size: "118 MB",
  },
  {
    id: "whisper-base",
    name: "Whisper Base",
    tag: "Lightweight TR/EN · 57 MB",
    size: "57 MB",
  },
];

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

function inferClipLength(seconds: number): number {
  let closest = 30;
  let bestDiff = Infinity;
  for (const item of CLIP_LENGTHS) {
    const d = Math.abs(item.secs - seconds);
    if (d < bestDiff) {
      bestDiff = d;
      closest = item.secs;
    }
  }
  return closest;
}

export function WelcomeSetupView({
  settings,
  capabilities,
  installedSpeechModels,
  modelDownloads,
  onStartModelDownload,
  onFinish,
}: WelcomeSetupViewProps) {
  const [step, setStep] = useState<number>(1);
  const [direction, setDirection] = useState<"forward" | "backward">("forward");
  const [finishing, setFinishing] = useState(false);

  // Step 1 — Startup (BOTH checked by default per spec)
  const [startWithWindows, setStartWithWindows] = useState(true);
  const [startInTray, setStartInTray] = useState(true);
  const [autoStartBuffer, setAutoStartBuffer] = useState(true);

  // Step 2 — Core Hotkeys
  const [hotkeys, setHotkeys] = useState({
    saveClip: settings.hotkeys.saveClip || "Alt+F10",
    toggleRecording: settings.hotkeys.toggleRecording || "Alt+F9",
    addBookmark: settings.hotkeys.addBookmark || "Alt+F8",
  });
  const [recordingKey, setRecordingKey] = useState<
    "saveClip" | "toggleRecording" | "addBookmark" | null
  >(null);

  // Step 3 — Video & Audio
  const [resolution, setResolution] = useState(settings.capture.resolution || "1080p");
  const [fps, setFps] = useState(settings.capture.fps || 60);
  const [clipLength, setClipLength] = useState<number>(() =>
    inferClipLength(settings.capture.durationSeconds)
  );
  const [gameAudio, setGameAudio] = useState(settings.capture.systemVolume > 0.01);
  const [outputDevice, setOutputDevice] = useState<string>(settings.capture.outputDevice ?? "");
  const [microphone, setMicrophone] = useState(
    !settings.capture.micMuted && settings.capture.audioMode !== "system_only"
  );
  const [micDevice, setMicDevice] = useState<string>(settings.capture.micDevice ?? "");

  // Step 4 — Voice Command Model (Whisper Base EN selected by default)
  const [selectedModel, setSelectedModel] = useState<string>("whisper-base-en");

  useEffect(() => {
    if (!recordingKey) return;
    const onKeyDown = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") {
        setRecordingKey(null);
        return;
      }
      const combo = formatKeyCombo(e);
      if (combo) {
        setHotkeys((prev) => ({ ...prev, [recordingKey]: combo }));
        setRecordingKey(null);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [recordingKey]);

  const goBack = () => {
    if (step <= 1) return;
    setRecordingKey(null);
    setDirection("backward");
    setStep((s) => Math.max(1, s - 1));
  };

  const goForward = async () => {
    setRecordingKey(null);
    if (step < TOTAL_STEPS) {
      setDirection("forward");
      setStep((s) => Math.min(TOTAL_STEPS, s + 1));
      return;
    }

    setFinishing(true);
    try {
      const next: AppSettings = {
        ...settings,
        hotkeys: {
          ...settings.hotkeys,
          saveClip: hotkeys.saveClip,
          toggleRecording: hotkeys.toggleRecording,
          addBookmark: hotkeys.addBookmark,
        },
        capture: {
          ...settings.capture,
          startWithWindows,
          startInTray,
          autoStartBuffer,
          resolution,
          fps,
          durationSeconds: clipLength,
          audioMode: microphone ? "system_and_mic_separate" : "system_only",
          micMuted: !microphone,
          micDevice: micDevice || null,
          outputDevice: outputDevice || null,
          systemVolume: gameAudio
            ? settings.capture.systemVolume > 0.05
              ? settings.capture.systemVolume
              : 1.0
            : 0.0,
        },
        autoClip: {
          ...settings.autoClip,
          voiceCommandModel: selectedModel,
        },
        onboardingCompleted: true,
      };
      await onFinish(next);
    } finally {
      setFinishing(false);
    }
  };

  const activeLengthIdx = Math.max(
    0,
    CLIP_LENGTHS.findIndex((item) => item.secs === clipLength)
  );

  return (
    <div className="onboard-backdrop">
      <div className="onboard-modal" role="dialog" aria-modal="true" aria-label="PeakFrame Setup">
        {/* Top Progress Header */}
        <header className="onboard-header">
          <div className="onboard-dots" aria-label={`Step ${step} of ${TOTAL_STEPS}`}>
            {[1, 2, 3, 4].map((idx) => (
              <span
                key={idx}
                className={`onboard-dot ${
                  idx === step ? "active" : idx < step ? "done" : ""
                }`}
              />
            ))}
          </div>
          <span className="onboard-step-label tnum">
            Step {step} of {TOTAL_STEPS}
          </span>
        </header>

        {/* Fixed-height Sliding Content Viewport */}
        <div className="onboard-stage">
          <div
            key={step}
            className={`onboard-slide ${
              direction === "forward" ? "slide-from-right" : "slide-from-left"
            }`}
          >
            {/* STEP 1 — Welcome & Startup */}
            {step === 1 && (
              <div className="onboard-step-body">
                <div className="onboard-brand-row">
                  <div className="onboard-logo-mark">
                    <Clapperboard size={18} />
                  </div>
                  <div>
                    <div className="onboard-app-name">PeakFrame</div>
                    <div className="onboard-app-tag">Lightweight Game Clipping</div>
                  </div>
                </div>

                <div className="onboard-intro">
                  <h1 className="onboard-title">Welcome to PeakFrame</h1>
                  <p className="onboard-desc">
                    Capture clutch highlights in the background with zero FPS drop. Trim, caption,
                    and share clips in seconds—let’s dial in your defaults.
                  </p>
                </div>

                <div className="onboard-check-list">
                  <button
                    type="button"
                    role="checkbox"
                    aria-checked={startWithWindows}
                    className={`onboard-check-row ${startWithWindows ? "checked" : ""}`}
                    onClick={() => setStartWithWindows((v) => !v)}
                  >
                    <span className={`onboard-checkbox ${startWithWindows ? "checked" : ""}`}>
                      {startWithWindows && <Check size={12} strokeWidth={3} />}
                    </span>
                    <div className="onboard-check-text">
                      <span className="onboard-check-title">Launch on Windows startup</span>
                      <span className="onboard-check-sub">
                        Start PeakFrame automatically when you boot up
                      </span>
                    </div>
                  </button>

                  {startWithWindows && (
                    <div className="sub-setting-rail">
                      <button
                        type="button"
                        role="checkbox"
                        aria-checked={startInTray}
                        className={`onboard-check-row ${startInTray ? "checked" : ""}`}
                        onClick={() => setStartInTray((v) => !v)}
                      >
                        <span className={`onboard-checkbox ${startInTray ? "checked" : ""}`}>
                          {startInTray && <Check size={12} strokeWidth={3} />}
                        </span>
                        <div className="onboard-check-text">
                          <span className="onboard-check-title">Launch in system tray</span>
                          <span className="onboard-check-sub">
                            Start hidden in the tray on Windows boot
                          </span>
                        </div>
                      </button>
                    </div>
                  )}

                  <button
                    type="button"
                    role="checkbox"
                    aria-checked={autoStartBuffer}
                    className={`onboard-check-row ${autoStartBuffer ? "checked" : ""}`}
                    onClick={() => setAutoStartBuffer((v) => !v)}
                  >
                    <span className={`onboard-checkbox ${autoStartBuffer ? "checked" : ""}`}>
                      {autoStartBuffer && <Check size={12} strokeWidth={3} />}
                    </span>
                    <div className="onboard-check-text">
                      <span className="onboard-check-title">Automatically start buffer</span>
                      <span className="onboard-check-sub">
                        Keep instant replay ready as soon as PeakFrame opens
                      </span>
                    </div>
                  </button>
                </div>
              </div>
            )}

            {/* STEP 2 — Shortcut Settings */}
            {step === 2 && (
              <div className="onboard-step-body">
                <div className="onboard-step-head">
                  <span className="onboard-step-icon">
                    <Keyboard size={16} />
                  </span>
                  <div>
                    <h2 className="onboard-title">Shortcut Settings</h2>
                    <p className="onboard-desc">
                      Click any shortcut below and press a key combination to rebind it.
                    </p>
                  </div>
                </div>

                <div className="onboard-hotkey-list">
                  {HOTKEY_ROWS.map((row) => {
                    const isListening = recordingKey === row.key;
                    const value = hotkeys[row.key];
                    const tokens = value.split("+").filter(Boolean);
                    return (
                      <div
                        key={row.key}
                        className={`onboard-hotkey-row ${isListening ? "recording" : ""}`}
                      >
                        <div className="onboard-hotkey-info">
                          <span className="onboard-hotkey-label">{row.label}</span>
                          <span className="onboard-hotkey-desc">{row.desc}</span>
                        </div>

                        <div className="onboard-hotkey-actions">
                          <button
                            type="button"
                            className={`onboard-keycap-btn ${isListening ? "recording" : ""}`}
                            onClick={() =>
                              setRecordingKey((cur) => (cur === row.key ? null : row.key))
                            }
                          >
                            {isListening ? (
                              <span className="onboard-listening-txt">Press keys...</span>
                            ) : (
                              <span className="onboard-keycaps">
                                {tokens.map((tok, i) => (
                                  <span key={`${tok}-${i}`} className="onboard-keycap-wrap">
                                    {i > 0 && <span className="onboard-plus">+</span>}
                                    <kbd className="onboard-kbd">{tok}</kbd>
                                  </span>
                                ))}
                              </span>
                            )}
                          </button>
                          <button
                            type="button"
                            className="btn btn-sm btn-ghost btn-icon"
                            title={`Reset to ${row.defaultVal}`}
                            aria-label={`Reset ${row.label}`}
                            onClick={() =>
                              setHotkeys((prev) => ({ ...prev, [row.key]: row.defaultVal }))
                            }
                          >
                            <RotateCcw size={12} />
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            )}

            {/* STEP 3 — Video & Audio Options */}
            {step === 3 && (
              <div className="onboard-step-body">
                <div className="onboard-step-head">
                  <span className="onboard-step-icon">
                    <Monitor size={16} />
                  </span>
                  <div>
                    <h2 className="onboard-title">Video & Audio Options</h2>
                    <p className="onboard-desc">
                      Choose your capture quality, replay length, and audio devices.
                    </p>
                  </div>
                </div>

                <div className="onboard-va-stack">
                  {/* Video Row */}
                  <div className="onboard-field-grid">
                    <div className="field">
                      <label>Resolution</label>
                      <select
                        className="select select-sm"
                        value={resolution}
                        onChange={(e) => setResolution(e.target.value)}
                      >
                        <option value="source">Native</option>
                        <option value="1440p">1440p</option>
                        <option value="1080p">1080p</option>
                        <option value="720p">720p</option>
                      </select>
                    </div>
                    <div className="field">
                      <label>Frame Rate</label>
                      <select
                        className="select select-sm"
                        value={fps}
                        onChange={(e) => setFps(Number(e.target.value))}
                      >
                        <option value={30}>30 FPS</option>
                        <option value={60}>60 FPS</option>
                        <option value={120}>120 FPS</option>
                      </select>
                    </div>
                  </div>

                  {/* Clip Length Segmented Control */}
                  <div className="field">
                    <label>
                      <span>Clip Length</span>
                      <span className="field-hint tnum">
                        Last {CLIP_LENGTHS[activeLengthIdx]?.label}
                      </span>
                    </label>
                    <div className="onboard-segmented" role="radiogroup" aria-label="Clip Length">
                      <div
                        className="onboard-segmented-thumb"
                        style={{ transform: `translateX(${activeLengthIdx * 100}%)` }}
                        aria-hidden="true"
                      />
                      {CLIP_LENGTHS.map((item) => (
                        <button
                          key={item.secs}
                          type="button"
                          role="radio"
                          aria-checked={clipLength === item.secs}
                          className={`onboard-segmented-btn ${
                            clipLength === item.secs ? "active" : ""
                          }`}
                          onClick={() => setClipLength(item.secs)}
                        >
                          {item.label}
                        </button>
                      ))}
                    </div>
                  </div>

                  {/* Audio Sources */}
                  <div className="onboard-audio-box">
                    <div className="onboard-audio-row">
                      <div className="onboard-audio-left">
                        <Volume2 size={14} color={gameAudio ? "#a78bfa" : "#64748b"} />
                        <span className="onboard-audio-label">Game Audio</span>
                      </div>
                      <select
                        className="select select-sm onboard-audio-select"
                        disabled={!gameAudio}
                        value={outputDevice}
                        onChange={(e) => setOutputDevice(e.target.value)}
                      >
                        <option value="">Default Output</option>
                        {(capabilities?.outputDevices ?? []).map((d) => (
                          <option key={d.name} value={d.name}>
                            {d.name}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        className={`switch ${gameAudio ? "on" : ""}`}
                        onClick={() => setGameAudio((v) => !v)}
                        aria-pressed={gameAudio}
                        aria-label="Toggle Game Audio"
                      >
                        <span className="switch-knob" />
                      </button>
                    </div>

                    <div className="onboard-audio-divider" />

                    <div className="onboard-audio-row">
                      <div className="onboard-audio-left">
                        <Mic size={14} color={microphone ? "#a78bfa" : "#64748b"} />
                        <span className="onboard-audio-label">Microphone</span>
                      </div>
                      <select
                        className="select select-sm onboard-audio-select"
                        disabled={!microphone}
                        value={micDevice}
                        onChange={(e) => setMicDevice(e.target.value)}
                      >
                        <option value="">Default Mic</option>
                        {(capabilities?.inputDevices ?? []).map((d) => (
                          <option key={d.name} value={d.name}>
                            {d.name}
                          </option>
                        ))}
                      </select>
                      <button
                        type="button"
                        className={`switch ${microphone ? "on" : ""}`}
                        onClick={() => setMicrophone((v) => !v)}
                        aria-pressed={microphone}
                        aria-label="Toggle Microphone"
                      >
                        <span className="switch-knob" />
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            )}

            {/* STEP 4 — Voice Command Clipping */}
            {step === 4 && (
              <div className="onboard-step-body">
                <div className="onboard-step-head">
                  <span className="onboard-step-icon">
                    <MessageSquareQuote size={16} />
                  </span>
                  <div>
                    <h2 className="onboard-title">Voice Command Clipping</h2>
                    <p className="onboard-desc">
                      Save clips hands-free by saying a wake phrase like “PeakFrame, clip that”.
                      Download an offline speech model now—downloads keep running if you click
                      Finish.
                    </p>
                  </div>
                </div>

                <div className="onboard-model-list" role="radiogroup" aria-label="Voice AI Model">
                  {ONBOARDING_MODELS.map((m) => {
                    const isSelected = selectedModel === m.id;
                    const isInstalled = installedSpeechModels.includes(m.id);
                    const dl = modelDownloads[m.id] ?? null;
                    return (
                      <div
                        key={m.id}
                        className={`onboard-model-card ${isSelected ? "selected" : ""}`}
                        onClick={() => setSelectedModel(m.id)}
                      >
                        <div className="onboard-model-top">
                          <div className="onboard-model-left">
                            <span className={`onboard-radio ${isSelected ? "checked" : ""}`} />
                            <div className="onboard-model-meta">
                              <div className="onboard-model-name-row">
                                <span className="onboard-model-name">{m.name}</span>
                                {m.recommended && (
                                  <span className="onboard-rec-pill">
                                    <Sparkles size={9} />
                                    Recommended
                                  </span>
                                )}
                              </div>
                              <span className="onboard-model-tag">{m.tag}</span>
                            </div>
                          </div>

                          <div
                            className="onboard-model-action"
                            onClick={(e) => e.stopPropagation()}
                          >
                            {dl ? (
                              <span className="pill pill-accent tnum">{dl.percent}%</span>
                            ) : isInstalled ? (
                              <button
                                type="button"
                                className={`btn btn-sm ${
                                  isSelected ? "btn-primary" : "btn-active"
                                }`}
                                onClick={() => setSelectedModel(m.id)}
                              >
                                {isSelected ? (
                                  <>
                                    <Check size={12} />
                                    Selected
                                  </>
                                ) : (
                                  "Select"
                                )}
                              </button>
                            ) : (
                              <button
                                type="button"
                                className="btn btn-sm"
                                onClick={() => {
                                  setSelectedModel(m.id);
                                  onStartModelDownload(m.id, true);
                                }}
                              >
                                <Download size={12} />
                                Download
                              </button>
                            )}
                          </div>
                        </div>

                        {dl && (
                          <div className="onboard-dl-bar">
                            <div className="download-progress-track">
                              <div
                                className="download-progress-fill"
                                style={{ width: `${dl.percent}%` }}
                              />
                            </div>
                            <div className="onboard-dl-caption tnum">
                              <span>
                                {dl.stage === "downloading_runtime"
                                  ? "Downloading runtime..."
                                  : dl.stage === "extracting"
                                    ? "Extracting runtime..."
                                    : dl.stage === "loading"
                                      ? "Loading model..."
                                      : "Downloading..."}
                              </span>
                              <span>
                                {dl.totalBytes > 1024
                                  ? `${formatBytes(dl.downloadedBytes)} / ${formatBytes(dl.totalBytes)}`
                                  : `${dl.percent}%`}
                              </span>
                            </div>
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </div>
            )}
          </div>
        </div>

        {/* Fixed Bottom Navigation Footer */}
        <footer className="onboard-footer">
          <button
            type="button"
            className={`btn btn-sm onboard-back-btn ${step === 1 ? "is-hidden" : ""}`}
            disabled={step === 1 || finishing}
            onClick={goBack}
          >
            <ArrowLeft size={14} />
            Back
          </button>

          <button
            type="button"
            className="btn btn-sm btn-primary onboard-next-btn"
            disabled={finishing}
            onClick={goForward}
          >
            {step === TOTAL_STEPS ? (
              <>
                {finishing ? "Saving..." : "Finish"}
                <Check size={14} />
              </>
            ) : (
              <>
                Next
                <ArrowRight size={14} />
              </>
            )}
          </button>
        </footer>
      </div>
    </div>
  );
}

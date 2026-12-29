import { useEffect, useMemo, useState } from "react";
import {
  CheckCircle2,
  Cpu,
  Download,
  Lock,
  MessageSquareQuote,
  Mic,
  Play,
  Plus,
  RotateCcw,
  Save,
  Sparkles,
  X,
  Zap,
} from "lucide-react";
import type {
  AppSettings,
  AutoClipSettings,
  AutoClipStatus,
  CaptureStatus,
  ClipEntry,
  ModelDownloadProgress,
  VoiceTestResult,
} from "../types";
import { formatBytes } from "../api";
import { ClipCard } from "./ClipCard";

interface AutoClipViewProps {
  settings: AppSettings;
  captureStatus: CaptureStatus;
  autoStatus: AutoClipStatus | null;
  modelDownloads: Record<string, ModelDownloadProgress>;
  clips: ClipEntry[];
  gameIcons: Record<string, string>;
  favorites: Set<string>;
  onToggleFavorite: (clipId: string) => void;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onDownloadModel: () => Promise<void>;
  onLoadModel: (modelId: string) => Promise<void>;
  onDownloadSpeechModel: (modelId: string) => Promise<void>;
  onStartVoiceTest: () => Promise<void>;
  onFinishVoiceTest: () => Promise<VoiceTestResult>;
  onCancelVoiceTest: () => Promise<void>;
  onSimulateTrigger: (label: string) => Promise<void>;
  onStartBuffer: () => void;
  onOpenClipById: (clipId: string) => void;
  onCopyClip: (clip: ClipEntry) => void;
  onDeleteClip: (clip: ClipEntry) => Promise<void>;
}

const SPEECH_MODEL_OPTIONS: {
  id: string;
  label: string;
  size: string;
  recommended?: boolean;
}[] = [
  {
    id: "moonshine-base-en",
    label: "Moonshine Base (274 MB · Recommended)",
    size: "274 MB",
    recommended: true,
  },
  {
    id: "whisper-small",
    label: "Whisper Small Q5 (181 MB · Recommended)",
    size: "181 MB",
    recommended: true,
  },
  {
    id: "moonshine-tiny-en",
    label: "Moonshine Tiny (118 MB · Ultra-Fast)",
    size: "118 MB",
  },
  {
    id: "whisper-small-en",
    label: "Whisper Small EN (181 MB)",
    size: "181 MB",
  },
  {
    id: "whisper-base-en",
    label: "Whisper Base EN (57 MB · Lightweight)",
    size: "57 MB",
  },
  {
    id: "whisper-base",
    label: "Whisper Base Q5 (57 MB · Lightweight)",
    size: "57 MB",
  },
];

function downloadStageLabel(stage: string): string {
  switch (stage) {
    case "downloading_runtime":
      return "Downloading runtime";
    case "extracting":
      return "Extracting runtime";
    case "loading":
      return "Loading model";
    default:
      return "Downloading";
  }
}

export function AutoClipView({
  settings,
  captureStatus,
  autoStatus,
  modelDownloads,
  clips,
  gameIcons,
  favorites,
  onToggleFavorite,
  onSaveSettings,
  onDownloadModel,
  onLoadModel,
  onDownloadSpeechModel,
  onStartVoiceTest,
  onFinishVoiceTest,
  onCancelVoiceTest,
  onSimulateTrigger,
  onStartBuffer,
  onOpenClipById,
  onCopyClip,
  onDeleteClip,
}: AutoClipViewProps) {
  const [draft, setDraft] = useState<AutoClipSettings>(settings.autoClip);
  const [saving, setSaving] = useState(false);
  const [downloadingYamnet, setDownloadingYamnet] = useState(false);
  const [downloadingSpeech, setDownloadingSpeech] = useState(false);
  const [loadingSpeech, setLoadingSpeech] = useState(false);
  const [loadingYamnet, setLoadingYamnet] = useState(false);
  const [newPhrase, setNewPhrase] = useState("");
  const [voiceTesting, setVoiceTesting] = useState(false);
  const [voiceTestBusy, setVoiceTestBusy] = useState(false);
  const [voiceTestResult, setVoiceTestResult] = useState<VoiceTestResult | null>(null);
  const [voiceTestError, setVoiceTestError] = useState<string | null>(null);

  useEffect(() => {
    return () => {
      onCancelVoiceTest().catch(() => {});
    };
  }, [onCancelVoiceTest]);

  const handleToggleVoiceTest = async () => {
    setVoiceTestError(null);
    if (!voiceTesting) {
      setVoiceTestBusy(true);
      try {
        if (dirty) {
          await onSaveSettings({
            ...settings,
            autoClip: {
              ...draft,
              micLaughterEnabled: yamnetInstalled ? draft.micLaughterEnabled : false,
            },
          });
        }
        await onStartVoiceTest();
        setVoiceTestResult(null);
        setVoiceTesting(true);
      } catch (e) {
        setVoiceTestError(String(e));
      } finally {
        setVoiceTestBusy(false);
      }
    } else {
      setVoiceTestBusy(true);
      try {
        const res = await onFinishVoiceTest();
        setVoiceTestResult(res);
      } catch (e) {
        setVoiceTestError(String(e));
      } finally {
        setVoiceTesting(false);
        setVoiceTestBusy(false);
      }
    }
  };

  useEffect(() => {
    setDraft(settings.autoClip);
  }, [settings.autoClip]);

  const yamnetInstalled = Boolean(autoStatus?.yamnetInstalled);
  const yamnetLoaded = Boolean(autoStatus?.yamnetLoaded);
  const effectiveLaughterEnabled = yamnetInstalled && draft.micLaughterEnabled;

  // Keep local draft synced off if YAMNet isn't downloaded
  useEffect(() => {
    if (autoStatus && !autoStatus.yamnetInstalled && draft.micLaughterEnabled) {
      setDraft((prev) => ({ ...prev, micLaughterEnabled: false }));
    }
  }, [autoStatus, draft.micLaughterEnabled]);

  const dirty = useMemo(
    () => JSON.stringify(draft) !== JSON.stringify(settings.autoClip),
    [draft, settings.autoClip]
  );

  const patch = (partial: Partial<AutoClipSettings>) => {
    setDraft((prev) => ({ ...prev, ...partial }));
  };

  const effectiveModelId = SPEECH_MODEL_OPTIONS.some((m) => m.id === draft.voiceCommandModel)
    ? draft.voiceCommandModel
    : SPEECH_MODEL_OPTIONS[0].id;

  useEffect(() => {
    if (effectiveModelId !== draft.voiceCommandModel) {
      setDraft((prev) => ({ ...prev, voiceCommandModel: effectiveModelId }));
    }
  }, [effectiveModelId, draft.voiceCommandModel]);

  const addPhrase = () => {
    const trimmed = newPhrase.trim();
    if (!trimmed) return;
    if (draft.voiceCommandPhrases.some((p) => p.toLowerCase() === trimmed.toLowerCase())) {
      setNewPhrase("");
      return;
    }
    patch({ voiceCommandPhrases: [...draft.voiceCommandPhrases, trimmed] });
    setNewPhrase("");
  };

  const removePhrase = (phrase: string) => {
    const next = draft.voiceCommandPhrases.filter((p) => p !== phrase);
    if (next.length > 0) {
      patch({ voiceCommandPhrases: next });
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveSettings({
        ...settings,
        autoClip: {
          ...draft,
          micLaughterEnabled: yamnetInstalled ? draft.micLaughterEnabled : false,
        },
      });
    } finally {
      setSaving(false);
    }
  };

  const handleDownloadYamnet = async () => {
    setDownloadingYamnet(true);
    try {
      await onDownloadModel();
    } finally {
      setDownloadingYamnet(false);
    }
  };

  const handleDownloadSpeech = async () => {
    setDownloadingSpeech(true);
    try {
      const nextDraft = { ...draft, voiceCommandModel: effectiveModelId };
      if (nextDraft.voiceCommandModel !== settings.autoClip.voiceCommandModel) {
        await onSaveSettings({ ...settings, autoClip: nextDraft });
      }
      await onDownloadSpeechModel(effectiveModelId);
    } finally {
      setDownloadingSpeech(false);
    }
  };

  const handleLoadSpeech = async () => {
    setLoadingSpeech(true);
    try {
      const nextDraft = { ...draft, voiceCommandModel: effectiveModelId };
      if (nextDraft.voiceCommandModel !== settings.autoClip.voiceCommandModel) {
        await onSaveSettings({ ...settings, autoClip: nextDraft });
      }
      await onLoadModel(effectiveModelId);
    } finally {
      setLoadingSpeech(false);
    }
  };

  const handleLoadYamnet = async () => {
    setLoadingYamnet(true);
    try {
      await onLoadModel("yamnet");
    } finally {
      setLoadingYamnet(false);
    }
  };

  const clipById = useMemo(() => {
    const map = new Map<string, ClipEntry>();
    for (const c of clips) map.set(c.id, c);
    return map;
  }, [clips]);

  const sessionCaptures = useMemo(() => {
    const logs = autoStatus?.recentTriggers ?? [];
    return logs
      .map((log) => ({
        log,
        clip: log.clipId ? clipById.get(log.clipId) ?? null : null,
      }))
      .filter((item): item is { log: typeof item.log; clip: ClipEntry } => item.clip !== null);
  }, [autoStatus?.recentTriggers, clipById]);

  const micLive = captureStatus.bufferRunning || Boolean(autoStatus?.micTestActive);
  const micDb = autoStatus?.micLevelDb ?? -60;
  const micPct = Math.min(100, Math.max(0, ((micDb + 60) / 60) * 100));
  const threshPct = Math.min(100, Math.max(0, ((draft.micHypeThresholdDb + 60) / 60) * 100));
  const laughPct = yamnetLoaded ? Math.round((autoStatus?.laughterScore ?? 0) * 100) : 0;
  const laughThreshPct = Math.round(draft.micLaughterConfidence * 100);

  const selectedModelMeta =
    SPEECH_MODEL_OPTIONS.find((m) => m.id === effectiveModelId) ?? SPEECH_MODEL_OPTIONS[0];
  const selectedModelMatchesLoaded =
    Boolean(autoStatus?.speechModelLoaded) &&
    autoStatus?.speechModelId === effectiveModelId;
  const selectedModelInstalled =
    (autoStatus?.installedSpeechModels ?? []).includes(effectiveModelId) ||
    (Boolean(autoStatus?.speechModelInstalled) &&
      autoStatus?.speechModelId === effectiveModelId);

  const activeSpeechDownloads = useMemo(
    () =>
      Object.values(modelDownloads).filter(
        (d) => d.modelId !== "yamnet"
      ),
    [modelDownloads]
  );
  const selectedModelDownload = modelDownloads[effectiveModelId] ?? null;
  const yamnetDownload = modelDownloads["yamnet"] ?? null;

  return (
    <>
      <div className="page-header">
        <div className="page-title-wrap">
          <h1 className="page-title">Auto-Clip</h1>
          {autoStatus?.pendingAfterRoll && (
            <span className="pill pill-amber">{autoStatus.pendingAfterRoll}</span>
          )}
          {autoStatus &&
            autoStatus.cooldownRemainingSecs > 0 &&
            !autoStatus.pendingAfterRoll && (
              <span className="pill">Cooldown {autoStatus.cooldownRemainingSecs}s</span>
            )}
        </div>
        <div className="toolbar">
          {captureStatus.bufferRunning && (
            <button
              className="btn btn-sm"
              onClick={() => onSimulateTrigger("Test")}
              title="Trigger test save"
            >
              <Zap size={13} />
              Test
            </button>
          )}
          {dirty && (
            <button className="btn btn-sm" onClick={() => setDraft(settings.autoClip)}>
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

      <div className="page-scroll">
        <div className="cards-grid">
          {/* Master Auto-Clip Engine Card + Smoothly Nested Features */}
          <div className="card card-full engine-shell">
            <div className="card-header">
              <div className="toolbar" style={{ gap: 10 }}>
                <h2 className="card-title">
                  <Zap size={16} color={draft.enabled ? "#a78bfa" : "#64748b"} />
                  Auto-Clip Engine
                </h2>
                <span className={`pill ${draft.enabled ? "pill-accent" : ""}`}>
                  {draft.enabled ? "Enabled" : "Off"}
                </span>
              </div>
              <div className="toolbar">
                {!captureStatus.bufferRunning && draft.enabled && (
                  <button className="btn btn-sm btn-primary" onClick={onStartBuffer}>
                    <Play size={12} fill="currentColor" />
                    Start Buffer
                  </button>
                )}
                <button
                  type="button"
                  className={`switch ${draft.enabled ? "on" : ""}`}
                  onClick={() => patch({ enabled: !draft.enabled })}
                  aria-pressed={draft.enabled}
                >
                  <span className="switch-knob" />
                </button>
              </div>
            </div>

            {/* Smoothly collapsing nested region */}
            <div
              className={`engine-collapse ${draft.enabled ? "open" : ""}`}
              aria-hidden={!draft.enabled}
            >
              <div className="engine-collapse-inner">
                {/* Engine-wide Timing Settings (applies to nested triggers below) */}
                <div className="engine-timing-row field-row">
                  <div className="field">
                    <label>
                      <span>After-Roll</span>
                      <span className="tnum">{draft.afterRollSecs}s</span>
                    </label>
                    <input
                      className="range-input"
                      type="range"
                      min={0}
                      max={15}
                      step={1}
                      value={draft.afterRollSecs}
                      onChange={(e) => patch({ afterRollSecs: Number(e.target.value) })}
                    />
                  </div>
                  <div className="field">
                    <label>
                      <span>Cooldown</span>
                      <span className="tnum">{draft.cooldownSecs}s</span>
                    </label>
                    <input
                      className="range-input"
                      type="range"
                      min={5}
                      max={120}
                      step={5}
                      value={draft.cooldownSecs}
                      onChange={(e) => patch({ cooldownSecs: Number(e.target.value) })}
                    />
                  </div>
                </div>

                {/* Nested Trigger Modules */}
                <div className="engine-nested-rail">
                  {/* 1. Voice Command (Top) */}
                  <div className="nested-card nested-item-1">
                    <div className="card-header">
                      <h3 className="card-title">
                        <MessageSquareQuote size={16} color="#a78bfa" />
                        Voice Command
                      </h3>
                      <div className="toolbar">
                        {selectedModelMatchesLoaded ? (
                          <span className="pill pill-accent">
                            <Cpu size={11} />
                            {autoStatus?.speechEngineBackend || "Ready"}
                          </span>
                        ) : selectedModelInstalled ? (
                          <button
                            className="btn btn-sm"
                            disabled={loadingSpeech}
                            onClick={handleLoadSpeech}
                          >
                            <Cpu size={13} />
                            {loadingSpeech ? "Loading..." : "Load"}
                          </button>
                        ) : selectedModelDownload ? (
                          <span className="pill pill-accent tnum">
                            <Download size={11} />
                            {downloadStageLabel(selectedModelDownload.stage)}{" "}
                            {selectedModelDownload.percent}%
                          </span>
                        ) : (
                          <button
                            className="btn btn-sm"
                            disabled={downloadingSpeech}
                            onClick={handleDownloadSpeech}
                          >
                            <Download size={13} />
                            {downloadingSpeech
                              ? "Starting..."
                              : `Download (${selectedModelMeta.size})`}
                          </button>
                        )}
                        <button
                          type="button"
                          className={`switch ${draft.voiceCommandEnabled ? "on" : ""}`}
                          onClick={() => patch({ voiceCommandEnabled: !draft.voiceCommandEnabled })}
                        >
                          <span className="switch-knob" />
                        </button>
                      </div>
                    </div>

                    <div className="field">
                      <label>Model</label>
                      <select
                        className="select select-sm"
                        value={effectiveModelId}
                        onChange={(e) => patch({ voiceCommandModel: e.target.value })}
                      >
                        {SPEECH_MODEL_OPTIONS.map((opt) => (
                          <option key={opt.id} value={opt.id}>
                            {opt.label}
                          </option>
                        ))}
                      </select>
                    </div>

                    <div className="phrase-list">
                      {draft.voiceCommandPhrases.map((p) => (
                        <span key={p} className="phrase-chip">
                          {p}
                          {draft.voiceCommandPhrases.length > 1 && (
                            <button
                              type="button"
                              className="phrase-chip-x"
                              onClick={() => removePhrase(p)}
                              aria-label={`Remove ${p}`}
                            >
                              <X size={11} />
                            </button>
                          )}
                        </span>
                      ))}
                    </div>

                    <div className="toolbar toolbar-wrap">
                      <input
                        className="input input-sm"
                        style={{ width: 240 }}
                        placeholder="Add wake phrase..."
                        value={newPhrase}
                        onChange={(e) => setNewPhrase(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") addPhrase();
                        }}
                      />
                      <button className="btn btn-sm" onClick={addPhrase}>
                        <Plus size={13} />
                        Add
                      </button>

                      {selectedModelInstalled && (
                        <button
                          className={`btn btn-sm ${voiceTesting ? "btn-danger-solid" : ""}`}
                          disabled={voiceTestBusy}
                          onClick={handleToggleVoiceTest}
                          title="Record a test phrase and check recognition"
                        >
                          <Mic size={13} />
                          {voiceTestBusy
                            ? "..."
                            : voiceTesting
                              ? "Stop & Check"
                              : "Test Voice"}
                        </button>
                      )}

                      <div
                        style={{
                          marginLeft: "auto",
                          display: "flex",
                          alignItems: "center",
                          gap: 8,
                        }}
                      >
                        {voiceTestResult ? (
                          <>
                            <span
                              className={`pill ${
                                voiceTestResult.status === "matched" ? "pill-accent" : ""
                              }`}
                            >
                              {voiceTestResult.status === "matched"
                                ? `Matched · ${voiceTestResult.elapsedMs}ms`
                                : voiceTestResult.status === "no_speech"
                                  ? "No speech"
                                  : `No match · ${voiceTestResult.elapsedMs}ms`}
                            </span>
                            {voiceTestResult.transcript && (
                              <span className="field-hint">“{voiceTestResult.transcript}”</span>
                            )}
                          </>
                        ) : (
                          <>
                            {autoStatus?.lastVoiceMatchedPhrase && (
                              <span className="pill pill-accent">
                                <CheckCircle2 size={11} />
                                {autoStatus.lastVoiceMatchedPhrase}
                              </span>
                            )}
                            {autoStatus?.lastVoiceTranscript && (
                              <span className="field-hint">“{autoStatus.lastVoiceTranscript}”</span>
                            )}
                          </>
                        )}
                      </div>
                    </div>

                    {activeSpeechDownloads.length > 0 && (
                      <div className="download-progress-stack">
                        {activeSpeechDownloads.map((dl) => {
                          const opt = SPEECH_MODEL_OPTIONS.find((m) => m.id === dl.modelId);
                          const title = opt?.label.split(" (")[0] ?? dl.modelId;
                          return (
                            <div key={dl.modelId} className="download-progress-card">
                              <div className="download-progress-top">
                                <span className="download-progress-name">
                                  <Download size={12} color="#a78bfa" />
                                  {title} · {downloadStageLabel(dl.stage)}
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
                          );
                        })}
                      </div>
                    )}

                    {(voiceTestError || autoStatus?.micTestError || autoStatus?.speechError) && (
                      <div className="alert-box">
                        {voiceTestError || autoStatus?.micTestError || autoStatus?.speechError}
                      </div>
                    )}
                  </div>

                  {/* 2. Mic Triggers (Below Voice Command) */}
                  <div className="nested-card nested-item-2">
                    <div className="card-header">
                      <h3 className="card-title">
                        <Mic size={16} color="#a78bfa" />
                        Mic Triggers
                      </h3>
                      <div className="toolbar">
                        {micLive && <span className="pill pill-live">Live</span>}
                      </div>
                    </div>

                    <div className="meter-block">
                      <div className="meter-labels">
                        <span>
                          Mic <strong>{micDb.toFixed(1)} dB</strong>
                        </span>
                        <span className="field-hint">
                          {yamnetLoaded &&
                          autoStatus?.topPredictions &&
                          autoStatus.topPredictions.length > 0
                            ? autoStatus.topPredictions
                                .slice(0, 2)
                                .map((p) => `${p.label} ${Math.round(p.score * 100)}%`)
                                .join(" · ")
                            : `Threshold ${draft.micHypeThresholdDb.toFixed(0)} dB`}
                        </span>
                      </div>
                      <div className="meter-track">
                        <div
                          className={`meter-fill ${micDb >= draft.micHypeThresholdDb ? "hot" : ""}`}
                          style={{ width: `${micPct}%` }}
                        />
                        <div className="meter-marker" style={{ left: `${threshPct}%` }} />
                      </div>
                    </div>

                    <div className="field-row">
                      <div className="sub-panel">
                        <div className="card-header">
                          <div className="toggle-label">Hype Spike</div>
                          <button
                            type="button"
                            className={`switch ${draft.micHypeEnabled ? "on" : ""}`}
                            onClick={() => patch({ micHypeEnabled: !draft.micHypeEnabled })}
                          >
                            <span className="switch-knob" />
                          </button>
                        </div>
                        <div className="field">
                          <label>
                            <span>Threshold</span>
                            <span className="tnum">{draft.micHypeThresholdDb.toFixed(0)} dB</span>
                          </label>
                          <input
                            className="range-input"
                            type="range"
                            min={-35}
                            max={-2}
                            step={1}
                            value={draft.micHypeThresholdDb}
                            onChange={(e) => patch({ micHypeThresholdDb: Number(e.target.value) })}
                          />
                        </div>
                        <div className="field">
                          <label>
                            <span>Hold</span>
                            <span className="tnum">{draft.micHypeHoldMs} ms</span>
                          </label>
                          <input
                            className="range-input"
                            type="range"
                            min={150}
                            max={1200}
                            step={50}
                            value={draft.micHypeHoldMs}
                            onChange={(e) => patch({ micHypeHoldMs: Number(e.target.value) })}
                          />
                        </div>
                      </div>

                      {/* Laughter AI — single YAMNet download/load control */}
                      <div className={`sub-panel ${!yamnetInstalled ? "sub-panel-locked" : ""}`}>
                        <div className="card-header">
                          <div
                            className="toggle-label"
                            style={{ display: "flex", alignItems: "center", gap: 6 }}
                          >
                            <Sparkles size={13} color={yamnetInstalled ? "#a78bfa" : "#64748b"} />
                            Laughter AI
                            <span className="pill">BETA</span>
                          </div>
                          <div className="toolbar">
                            {yamnetLoaded ? (
                              <span className="pill pill-accent">YAMNet</span>
                            ) : yamnetInstalled ? (
                              <button
                                className="btn btn-sm"
                                disabled={loadingYamnet}
                                onClick={handleLoadYamnet}
                              >
                                <Cpu size={12} />
                                {loadingYamnet ? "..." : "Load"}
                              </button>
                            ) : null}
                            <button
                              type="button"
                              className={`switch ${effectiveLaughterEnabled ? "on" : ""}`}
                              disabled={!yamnetInstalled}
                              title={
                                yamnetInstalled
                                  ? "Toggle Laughter AI"
                                  : "Download YAMNet model first"
                              }
                              onClick={() => {
                                if (!yamnetInstalled) return;
                                patch({ micLaughterEnabled: !draft.micLaughterEnabled });
                              }}
                            >
                              <span className="switch-knob" />
                            </button>
                          </div>
                        </div>

                        {!yamnetInstalled ? (
                          yamnetDownload ? (
                            <div className="download-progress-card">
                              <div className="download-progress-top">
                                <span className="download-progress-name">
                                  <Download size={12} color="#a78bfa" />
                                  YAMNet · {downloadStageLabel(yamnetDownload.stage)}
                                </span>
                                <span className="download-progress-meta tnum">
                                  <strong>{yamnetDownload.percent}%</strong>
                                </span>
                              </div>
                              <div className="download-progress-track">
                                <div
                                  className="download-progress-fill"
                                  style={{ width: `${yamnetDownload.percent}%` }}
                                />
                              </div>
                            </div>
                          ) : (
                            <div className="model-gate-box">
                              <span
                                className="field-hint"
                                style={{ display: "inline-flex", alignItems: "center", gap: 6 }}
                              >
                                <Lock size={12} />
                                Requires YAMNet
                              </span>
                              <button
                                className="btn btn-sm btn-primary"
                                disabled={downloadingYamnet}
                                onClick={handleDownloadYamnet}
                              >
                                <Download size={12} />
                                {downloadingYamnet ? "Downloading..." : "Download YAMNet (15 MB)"}
                              </button>
                            </div>
                          )
                        ) : (
                          <>
                            <div className="meter-block">
                              <div className="meter-labels">
                                <span>
                                  Score <strong>{laughPct}%</strong>
                                </span>
                                <span className="field-hint">≥ {laughThreshPct}%</span>
                              </div>
                              <div className="meter-track">
                                <div
                                  className={`meter-fill ${laughPct >= laughThreshPct ? "hot" : ""}`}
                                  style={{ width: `${laughPct}%` }}
                                />
                                <div
                                  className="meter-marker"
                                  style={{ left: `${laughThreshPct}%` }}
                                />
                              </div>
                            </div>

                            <div className="field">
                              <label>
                                <span>Confidence</span>
                                <span className="tnum">{laughThreshPct}%</span>
                              </label>
                              <input
                                className="range-input"
                                type="range"
                                min={0.2}
                                max={0.9}
                                step={0.05}
                                value={draft.micLaughterConfidence}
                                onChange={(e) =>
                                  patch({ micLaughterConfidence: Number(e.target.value) })
                                }
                              />
                            </div>
                          </>
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>

          {/* Session Captures */}
          {sessionCaptures.length > 0 && (
            <div className="card card-full">
              <div className="card-header">
                <h2 className="card-title">Session Auto-Clips</h2>
                <span className="page-count">{sessionCaptures.length}</span>
              </div>
              <div className="clip-grid">
                {sessionCaptures.map(({ log, clip }) => (
                  <ClipCard
                    key={log.id}
                    clip={clip}
                    gameIconPath={clip.sourceApp ? gameIcons[clip.sourceApp] : null}
                    favorite={favorites.has(clip.id)}
                    triggerBadge={log.triggerLabel}
                    onOpen={() => onOpenClipById(clip.id)}
                    onCopy={onCopyClip}
                    onToggleFavorite={onToggleFavorite}
                    onDelete={onDeleteClip}
                  />
                ))}
              </div>
            </div>
          )}
        </div>
      </div>
    </>
  );
}

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  AlertTriangle,
  CheckCircle2,
  Clapperboard,
  Film,
  ImagePlus,
  PanelLeftClose,
  PanelLeftOpen,
  Play,
  Radio,
  Save,
  Settings,
  Square,
  Star,
  Zap,
} from "lucide-react";
import { api, formatBytes, formatDuration, isTauriRuntime, onPreviewEvent } from "./api";
import { AutoClipView } from "./components/AutoClipView";
import { CaptureView } from "./components/CaptureView";
import { ClipPlayerView } from "./components/ClipPlayerView";
import { formatMbValue } from "./components/CompressSizeControl";
import { LibraryView } from "./components/LibraryView";
import { SettingsView } from "./components/SettingsView";
import { WelcomeSetupView } from "./components/WelcomeSetupView";
import type {
  AiModelInfo,
  AppSettings,
  AutoClipStatus,
  CaptureStatus,
  ClipEntry,
  FfmpegDownloadProgress,
  ModelDownloadProgress,
  StorageInfo,
  SystemCapabilities,
  TrimRequest,
} from "./types";

type NavPage = "library" | "capture" | "autoclip" | "settings";

const FAVORITES_KEY = "peakframe:favorites";

function loadFavorites(): Set<string> {
  try {
    const raw = localStorage.getItem(FAVORITES_KEY);
    if (!raw) return new Set();
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? new Set(parsed.filter((x) => typeof x === "string")) : new Set();
  } catch {
    return new Set();
  }
}

export default function App() {
  const [showWelcome, setShowWelcome] = useState<boolean>(false);
  const [page, setPage] = useState<NavPage>("library");
  const [sidebarCollapsed, setSidebarCollapsed] = useState(false);
  const [selectedGame, setSelectedGame] = useState<string | null>(null);
  const [favoritesOnly, setFavoritesOnly] = useState(false);
  const [favorites, setFavorites] = useState<Set<string>>(loadFavorites);
  const [activeClipId, setActiveClipId] = useState<string | null>(null);
  const [settings, setSettings] = useState<AppSettings | null>(null);
  const [status, setStatus] = useState<CaptureStatus | null>(null);
  const [capabilities, setCapabilities] = useState<SystemCapabilities | null>(null);
  const [storage, setStorage] = useState<StorageInfo | null>(null);
  const [clips, setClips] = useState<ClipEntry[]>([]);
  const [gameIcons, setGameIcons] = useState<Record<string, string>>({});
  const [autoStatus, setAutoStatus] = useState<AutoClipStatus | null>(null);
  const [aiModels, setAiModels] = useState<AiModelInfo[]>([]);
  const [modelDownloads, setModelDownloads] = useState<Record<string, ModelDownloadProgress>>({});
  const [ffmpegInstalling, setFfmpegInstalling] = useState(false);
  const [ffmpegProgress, setFfmpegProgress] = useState<FfmpegDownloadProgress | null>(null);
  const [busy, setBusy] = useState(false);
  const [banner, setBanner] = useState<{ text: string; kind: "ok" | "err" } | null>(null);
  const pageRef = useRef<NavPage>(page);
  pageRef.current = page;
  const autoPollInFlightRef = useRef(false);
  const lastAutoJsonRef = useRef<string>("");

  const activeClip = activeClipId
    ? clips.find((c) => c.id === activeClipId) ?? null
    : null;

  const gameFolders = useMemo(() => {
    const map = new Map<string, { name: string; count: number; latestAt: string }>();
    for (const c of clips) {
      const name = c.sourceApp?.trim() || "Other";
      const existing = map.get(name);
      if (existing) {
        existing.count += 1;
        if (c.createdAt > existing.latestAt) existing.latestAt = c.createdAt;
      } else {
        map.set(name, { name, count: 1, latestAt: c.createdAt });
      }
    }
    return Array.from(map.values()).sort((a, b) => b.latestAt.localeCompare(a.latestAt));
  }, [clips]);

  const favoriteCount = useMemo(
    () => clips.filter((c) => favorites.has(c.id)).length,
    [clips, favorites]
  );

  const toggleFavorite = useCallback((clipId: string) => {
    setFavorites((prev) => {
      const next = new Set(prev);
      if (next.has(clipId)) next.delete(clipId);
      else next.add(clipId);
      try {
        localStorage.setItem(FAVORITES_KEY, JSON.stringify(Array.from(next)));
      } catch {
        // ignore storage quota errors
      }
      return next;
    });
  }, []);

  const notifyBanner = useCallback((text: string, kind: "ok" | "err" = "ok") => {
    setBanner({ text, kind });
    window.setTimeout(() => {
      setBanner((prev) => (prev?.text === text ? null : prev));
    }, 3000);
  }, []);

  const loadGameIcons = useCallback(async () => {
    try {
      setGameIcons(await api.getGameIcons());
    } catch {
      // ignore icon lookup errors
    }
  }, []);

  const loadClips = useCallback(async () => {
    try {
      const list = await api.listClips();
      setClips(list);
      loadGameIcons();
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  }, [loadGameIcons, notifyBanner]);

  const loadStatus = useCallback(async () => {
    try {
      setStatus(await api.getStatus());
    } catch {
      // ignore transient error
    }
  }, []);

  const loadAutoStatus = useCallback(async () => {
    if (autoPollInFlightRef.current) return;
    autoPollInFlightRef.current = true;
    try {
      const next = await api.getAutoClipStatus();
      const serialized = JSON.stringify(next);
      if (serialized !== lastAutoJsonRef.current) {
        lastAutoJsonRef.current = serialized;
        setAutoStatus(next);
        if (next.activeDownloads) {
          setModelDownloads(next.activeDownloads);
        }
      }
    } catch {
      // ignore
    } finally {
      autoPollInFlightRef.current = false;
    }
  }, []);

  const loadAiModels = useCallback(async () => {
    try {
      setAiModels(await api.listAiModels());
    } catch {
      // ignore
    }
  }, []);

  const inspectStorage = useCallback(async (path: string) => {
    try {
      setStorage(await api.inspectStorage(path));
    } catch {
      // ignore
    }
  }, []);

  const refreshRunningApps = useCallback(async () => {
    try {
      const runningApps = await api.getRunningApps();
      setCapabilities((prev) => (prev ? { ...prev, runningApps } : prev));
    } catch {
      // ignore
    }
  }, []);

  const handleInstallFfmpeg = useCallback(async () => {
    setFfmpegInstalling(true);
    setFfmpegProgress({ stage: "downloading", downloadedBytes: 0, totalBytes: 0, percent: 0 });
    try {
      const caps = await api.installFfmpeg();
      setCapabilities(caps);
      await loadStatus();
      notifyBanner("FFmpeg installed & ready");
    } catch (e) {
      notifyBanner(String(e), "err");
    } finally {
      setFfmpegInstalling(false);
      setFfmpegProgress(null);
    }
  }, [loadStatus, notifyBanner]);

  useEffect(() => {
    (async () => {
      try {
        const [cfg, st, caps, list, icons, autoSt, models, downloads] = await Promise.all([
          api.getSettings(),
          api.getStatus(),
          api.getCapabilities(),
          api.listClips(),
          api.getGameIcons(),
          api.getAutoClipStatus(),
          api.listAiModels(),
          api.getModelDownloads(),
        ]);
        setSettings(cfg);
        setShowWelcome(!cfg.onboardingCompleted);
        setStatus(st);
        setCapabilities(caps);
        setClips(list);
        setGameIcons(icons);
        setAutoStatus(autoSt);
        setAiModels(models);
        setModelDownloads(downloads);
        inspectStorage(cfg.storage.destinationFolder);
      } catch (e) {
        notifyBanner(String(e), "err");
      }
    })();

    if (!isTauriRuntime()) {
      const offProgress = onPreviewEvent("model:download-progress", (payload) => {
        if (payload && typeof payload === "object") {
          setModelDownloads(payload as Record<string, ModelDownloadProgress>);
        }
      });
      const offAuto = onPreviewEvent("autoclip:updated", () => {
        loadAutoStatus();
        loadAiModels();
      });
      return () => {
        offProgress();
        offAuto();
      };
    }

    const unsubClips = listen("clips:updated", () => loadClips());
    const unsubStatus = listen("status:updated", () => loadStatus());
    const unsubIcons = listen("icons:updated", () => loadGameIcons());
    const unsubProgress = listen<Record<string, ModelDownloadProgress>>(
      "model:download-progress",
      (event) => {
        if (event.payload && typeof event.payload === "object") {
          setModelDownloads(event.payload);
        }
      }
    );
    const unsubFfmpeg = listen<FfmpegDownloadProgress>("ffmpeg:download-progress", (event) => {
      if (event.payload && typeof event.payload === "object") {
        setFfmpegProgress(event.payload);
      }
    });
    const unsubAuto = listen("autoclip:updated", () => {
      loadAutoStatus();
      if (pageRef.current === "settings") {
        loadAiModels();
      }
    });

    const interval = window.setInterval(loadStatus, 1500);
    return () => {
      window.clearInterval(interval);
      unsubClips.then((fn) => fn());
      unsubStatus.then((fn) => fn());
      unsubIcons.then((fn) => fn());
      unsubProgress.then((fn) => fn());
      unsubFfmpeg.then((fn) => fn());
      unsubAuto.then((fn) => fn());
    };
  }, [inspectStorage, loadAutoStatus, loadAiModels, loadClips, loadGameIcons, loadStatus, notifyBanner]);

  useEffect(() => {
    if (page !== "autoclip") {
      return;
    }
    let cancelled = false;
    api
      .startMicTest()
      .then((next) => {
        if (!cancelled) {
          lastAutoJsonRef.current = JSON.stringify(next);
          setAutoStatus(next);
        }
      })
      .catch(() => {
        if (!cancelled) loadAutoStatus();
      });
    const id = window.setInterval(loadAutoStatus, 400);
    return () => {
      cancelled = true;
      window.clearInterval(id);
      api.stopMicTest().catch(() => {});
    };
  }, [page, loadAutoStatus]);

  const handleSaveSettings = async (next: AppSettings) => {
    try {
      const saved = await api.updateSettings(next);
      setSettings(saved);
      await loadStatus();
      notifyBanner("Settings saved");
    } catch (e) {
      notifyBanner(String(e), "err");
      throw e;
    }
  };

  const handleStartBuffer = async () => {
    setBusy(true);
    try {
      setStatus(await api.startBuffer());
      notifyBanner("Buffer started");
    } catch (e) {
      notifyBanner(String(e), "err");
    } finally {
      setBusy(false);
    }
  };

  const handleStopBuffer = async () => {
    setBusy(true);
    try {
      setStatus(await api.stopBuffer());
      notifyBanner("Buffer stopped");
    } finally {
      setBusy(false);
    }
  };

  const handleSaveClip = async () => {
    setBusy(true);
    try {
      const clip = await api.saveClipNow();
      await loadClips();
      notifyBanner(`Saved ${clip.title}`);
    } catch (e) {
      notifyBanner(String(e), "err");
    } finally {
      setBusy(false);
    }
  };

  const handleToggleManual = async () => {
    setBusy(true);
    try {
      const clip = await api.toggleManualRecording();
      await loadStatus();
      if (clip) {
        await loadClips();
        notifyBanner(`Saved ${clip.title}`);
      } else {
        notifyBanner("Recording started");
      }
    } catch (e) {
      notifyBanner(String(e), "err");
    } finally {
      setBusy(false);
    }
  };

  const handleAddBookmark = async () => {
    try {
      const secs = await api.addManualBookmark();
      await loadStatus();
      notifyBanner(`Bookmark at ${formatDuration(secs * 1000)}`);
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleRefresh = async () => {
    try {
      setClips(await api.scanClipsFolder());
      await loadGameIcons();
      if (settings) inspectStorage(settings.storage.destinationFolder);
      notifyBanner("Library synced");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleCopy = async (clip: ClipEntry) => {
    try {
      await api.copyClipToClipboard(clip.filePath);
      notifyBanner("Copied to clipboard");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleReveal = async (path: string) => {
    try {
      await api.openInExplorer(path);
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleRename = async (clip: ClipEntry, newTitle: string) => {
    try {
      const updated = await api.renameClip(clip.id, newTitle);
      await loadClips();
      notifyBanner("Renamed");
      return updated;
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleDelete = async (clip: ClipEntry) => {
    try {
      await api.deleteClip(clip.id);
      if (activeClipId === clip.id) setActiveClipId(null);
      await loadClips();
      notifyBanner("Moved to Recycle Bin");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleTrim = async (req: TrimRequest) => {
    try {
      const result = await api.trimClip(req);
      await loadClips();
      setActiveClipId(result.id);
      notifyBanner(`Exported ${result.title}`);
      return result;
    } catch (e) {
      notifyBanner(String(e), "err");
      throw e;
    }
  };

  const handleCompressForDiscord = async (clip: ClipEntry, targetMb: number) => {
    try {
      notifyBanner(`Compressing to ≤${formatMbValue(targetMb)} MB...`);
      const result = await api.compressClipForDiscord(clip.id, targetMb);
      await loadClips();
      await api.copyClipToClipboard(result.filePath);
      setActiveClipId(result.id);
      notifyBanner(`Compressed & copied (${formatBytes(result.fileSizeBytes)})`);
      return result;
    } catch (e) {
      notifyBanner(String(e), "err");
      throw e;
    }
  };

  const handleUploadDiscord = async (clip: ClipEntry) => {
    try {
      notifyBanner("Uploading to Discord...");
      const msg = await api.uploadClipToDiscord(clip.id);
      notifyBanner(msg);
    } catch (e) {
      notifyBanner(String(e), "err");
      throw e;
    }
  };

  const handlePickGameIcon = async (e: React.MouseEvent, gameName: string) => {
    e.stopPropagation();
    const picked = await open({
      multiple: false,
      title: `Icon for ${gameName}`,
      filters: [
        { name: "Icons & Images", extensions: ["png", "ico", "exe", "jpg", "jpeg", "webp"] },
      ],
    });
    if (typeof picked === "string" && picked.trim()) {
      try {
        await api.setCustomGameIcon(gameName, picked);
        await loadGameIcons();
        notifyBanner("Icon updated");
      } catch (err) {
        notifyBanner(String(err), "err");
      }
    }
  };

  const handleDownloadYamnet = async () => {
    try {
      await api.downloadYamnetModel();
      await Promise.all([loadAutoStatus(), loadAiModels()]);
      notifyBanner("YAMNet ready");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleStartModelDownload = async (modelId: string, autoSelect = false) => {
    try {
      await api.startModelDownload(modelId, autoSelect);
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleDownloadSpeech = async (modelId: string) => {
    try {
      await api.startModelDownload(modelId, true);
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleStartVoiceTest = async () => {
    const next = await api.startVoiceCommandTest();
    setAutoStatus(next);
  };

  const handleFinishVoiceTest = async () => {
    const result = await api.finishVoiceCommandTest();
    await loadAutoStatus();
    return result;
  };

  const handleCancelVoiceTest = async () => {
    try {
      const next = await api.cancelVoiceCommandTest();
      setAutoStatus(next);
    } catch {
      // ignore
    }
  };

  const handleInstallAiModel = async (modelId: string) => {
    try {
      const updated = await api.installAiModel(modelId);
      setAiModels(updated);
      const [cfg] = await Promise.all([api.getSettings(), loadAutoStatus()]);
      setSettings(cfg);
      notifyBanner("Model installed");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleLoadAiModel = async (modelId: string) => {
    try {
      const updated = await api.loadAiModel(modelId);
      setAiModels(updated);
      const [cfg] = await Promise.all([api.getSettings(), loadAutoStatus()]);
      setSettings(cfg);
      notifyBanner("Model loaded");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleUnloadAiModel = async (modelId: string) => {
    try {
      const updated = await api.unloadAiModel(modelId);
      setAiModels(updated);
      await loadAutoStatus();
      notifyBanner("Model unloaded");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleDeleteAiModel = async (modelId: string) => {
    try {
      const updated = await api.deleteAiModel(modelId);
      setAiModels(updated);
      const [cfg] = await Promise.all([api.getSettings(), loadAutoStatus()]);
      setSettings(cfg);
      notifyBanner("Model deleted");
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleSimulateTrigger = async (label: string) => {
    try {
      await api.simulateAutoTrigger(label);
      await loadAutoStatus();
      notifyBanner(`Triggered "${label}"`);
    } catch (e) {
      notifyBanner(String(e), "err");
    }
  };

  const handleCompleteWelcome = async (nextSettings: AppSettings) => {
    await handleSaveSettings({ ...nextSettings, onboardingCompleted: true });
    setShowWelcome(false);
  };

  if (!settings || !status) {
    return (
      <div className="app-shell">
        <aside className="sidebar">
          <div className="skeleton" style={{ height: 32, width: "70%" }} />
          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            <div className="skeleton" style={{ height: 34 }} />
            <div className="skeleton" style={{ height: 34 }} />
            <div className="skeleton" style={{ height: 34 }} />
            <div className="skeleton" style={{ height: 34 }} />
          </div>
          <div className="skeleton" style={{ height: 88, marginTop: "auto" }} />
        </aside>
        <main className="main-pane">
          <div className="page-header">
            <div className="skeleton" style={{ height: 22, width: 120 }} />
            <div className="skeleton" style={{ height: 32, width: 220 }} />
          </div>
          <div className="page-scroll">
            <div className="clip-grid">
              {Array.from({ length: 6 }).map((_, i) => (
                <div key={i} className="clip-card">
                  <div className="skeleton" style={{ aspectRatio: "16 / 9", borderRadius: 0 }} />
                  <div style={{ padding: 12, display: "flex", flexDirection: "column", gap: 8 }}>
                    <div className="skeleton" style={{ height: 14, width: "75%" }} />
                    <div className="skeleton" style={{ height: 11, width: "45%" }} />
                  </div>
                </div>
              ))}
            </div>
          </div>
        </main>
      </div>
    );
  }

  if (showWelcome) {
    return (
      <WelcomeSetupView
        settings={settings}
        capabilities={capabilities}
        installedSpeechModels={autoStatus?.installedSpeechModels ?? []}
        modelDownloads={modelDownloads}
        onStartModelDownload={handleStartModelDownload}
        onFinish={handleCompleteWelcome}
      />
    );
  }

  return (
    <div className="app-shell">
      {/* Zone 1: Collapsible Left Sidebar */}
      <aside className={`sidebar ${sidebarCollapsed ? "collapsed" : ""}`}>
        <div className="sidebar-top">
          <div className="brand">
            <div className="brand-mark">
              <Clapperboard size={15} />
            </div>
            {!sidebarCollapsed && <span className="brand-title">PeakFrame</span>}
          </div>
          <button
            className="sidebar-toggle"
            onClick={() => setSidebarCollapsed((v) => !v)}
            title={sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"}
            aria-label={sidebarCollapsed ? "Expand sidebar" : "Collapse sidebar"}
          >
            {sidebarCollapsed ? <PanelLeftOpen size={15} /> : <PanelLeftClose size={15} />}
          </button>
        </div>

        <nav className="nav">
          <button
            className={`nav-btn ${page === "library" && !selectedGame && !favoritesOnly ? "active" : ""}`}
            onClick={() => {
              setPage("library");
              setActiveClipId(null);
              setSelectedGame(null);
              setFavoritesOnly(false);
            }}
            title="Clips"
          >
            <Film size={16} />
            {!sidebarCollapsed && (
              <>
                <span>Clips</span>
                <span className="nav-count">{clips.length}</span>
              </>
            )}
          </button>

          <button
            className={`nav-btn ${page === "capture" ? "active" : ""}`}
            onClick={() => {
              setPage("capture");
              setActiveClipId(null);
            }}
            title="Capture"
          >
            <Radio size={16} />
            {!sidebarCollapsed && <span>Capture</span>}
          </button>

          <button
            className={`nav-btn ${page === "autoclip" ? "active" : ""}`}
            onClick={() => {
              setPage("autoclip");
              setActiveClipId(null);
            }}
            title="Auto-Clip"
          >
            <Zap size={16} />
            {!sidebarCollapsed && (
              <>
                <span>Auto-Clip</span>
                {settings.autoClip.enabled && <span className="nav-live-dot" title="Active" />}
              </>
            )}
          </button>

          <button
            className={`nav-btn ${page === "settings" ? "active" : ""}`}
            onClick={() => {
              setPage("settings");
              setActiveClipId(null);
              refreshRunningApps();
              loadAiModels();
            }}
            title="Settings"
          >
            <Settings size={16} />
            {!sidebarCollapsed && <span>Settings</span>}
          </button>
        </nav>

        {/* Games & Folders */}
        <div className="sidebar-section">
          {!sidebarCollapsed && <div className="sidebar-section-label">Folders</div>}

          <button
            className={`game-nav-item ${page === "library" && favoritesOnly ? "active" : ""}`}
            onClick={() => {
              setPage("library");
              setActiveClipId(null);
              setSelectedGame(null);
              setFavoritesOnly(true);
            }}
            title="Favorites"
          >
            <span className="game-nav-icon">
              <Star size={12} color="#fbbf24" fill={favoritesOnly ? "#fbbf24" : "none"} />
            </span>
            {!sidebarCollapsed && (
              <>
                <span className="game-nav-name">Favorites</span>
                <span className="nav-count">{favoriteCount}</span>
              </>
            )}
          </button>

          {gameFolders.map((folder) => {
            const iconPath = gameIcons[folder.name];
            const isActive = page === "library" && !favoritesOnly && selectedGame === folder.name;
            return (
              <div
                key={folder.name}
                className={`game-nav-item ${isActive ? "active" : ""}`}
                role="button"
                tabIndex={0}
                title={folder.name}
                onClick={() => {
                  setPage("library");
                  setActiveClipId(null);
                  setFavoritesOnly(false);
                  setSelectedGame(folder.name);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    setPage("library");
                    setActiveClipId(null);
                    setFavoritesOnly(false);
                    setSelectedGame(folder.name);
                  }
                }}
              >
                <span className="game-nav-icon">
                  {iconPath ? (
                    <img src={convertFileSrc(iconPath)} alt="" />
                  ) : (
                    folder.name.charAt(0).toUpperCase()
                  )}
                </span>
                {!sidebarCollapsed && (
                  <>
                    <span className="game-nav-name">{folder.name}</span>
                    <button
                      type="button"
                      className="game-nav-edit"
                      title="Change icon"
                      aria-label={`Change icon for ${folder.name}`}
                      onClick={(e) => handlePickGameIcon(e, folder.name)}
                    >
                      <ImagePlus size={12} />
                    </button>
                    <span className="nav-count">{folder.count}</span>
                  </>
                )}
              </div>
            );
          })}
        </div>

        {/* Bottom Capture Dock */}
        <div className="sidebar-dock">
          {!sidebarCollapsed ? (
            <>
              <div className="dock-status">
                <span
                  className={`status-dot ${
                    status.manualRecording
                      ? "recording"
                      : status.bufferRunning
                        ? "buffering"
                        : ""
                  }`}
                />
                <span className="tnum">
                  {status.manualRecording
                    ? `REC ${formatDuration(status.manualElapsedSecs * 1000)}`
                    : status.bufferRunning
                      ? `Buffer ${settings.capture.durationSeconds}s`
                      : "Idle"}
                </span>
              </div>
              <div className="dock-meta">
                {status.bufferRunning ? (
                  <>
                    <span>{status.liveFps > 0 ? `${status.liveFps.toFixed(0)} FPS` : "..."}</span>
                    <span>{status.bufferRamMb.toFixed(0)} MB</span>
                  </>
                ) : (
                  <>
                    <span>{status.activeEncoder}</span>
                    <span>{settings.hotkeys.saveClip}</span>
                  </>
                )}
              </div>
            </>
          ) : (
            <span
              className={`status-dot ${
                status.manualRecording
                  ? "recording"
                  : status.bufferRunning
                    ? "buffering"
                    : ""
              }`}
              title={status.bufferRunning ? "Buffering" : "Idle"}
            />
          )}

          <div className="dock-actions">
            {status.bufferRunning ? (
              <>
                <button
                  className={`btn btn-sm btn-primary ${sidebarCollapsed ? "btn-icon" : ""}`}
                  style={sidebarCollapsed ? undefined : { flex: 1 }}
                  disabled={busy}
                  onClick={handleSaveClip}
                  title="Save clip"
                >
                  <Save size={13} />
                  {!sidebarCollapsed && "Save Clip"}
                </button>
                <button
                  className="btn btn-sm btn-danger btn-icon"
                  disabled={busy}
                  onClick={handleStopBuffer}
                  title="Stop buffer"
                  aria-label="Stop buffer"
                >
                  <Square size={11} fill="currentColor" />
                </button>
              </>
            ) : (
              <button
                className={`btn btn-sm btn-primary ${sidebarCollapsed ? "btn-icon" : "full-width"}`}
                disabled={busy}
                onClick={handleStartBuffer}
                title="Start buffer"
              >
                <Play size={12} fill="currentColor" />
                {!sidebarCollapsed && "Start Buffer"}
              </button>
            )}
          </div>
        </div>
      </aside>

      {/* Zones 2 & 3: Main Workspace + Inspector */}
      <main className="main-pane">
        {page === "library" && activeClip ? (
          <ClipPlayerView
            clip={activeClip}
            gameIconPath={
              activeClip.sourceApp ? gameIcons[activeClip.sourceApp] ?? null : null
            }
            gameIcons={gameIcons}
            settings={settings}
            favorite={favorites.has(activeClip.id)}
            onToggleFavorite={() => toggleFavorite(activeClip.id)}
            onBack={() => setActiveClipId(null)}
            onTrim={handleTrim}
            onCompressDiscord={handleCompressForDiscord}
            onUploadDiscord={handleUploadDiscord}
            onCopy={handleCopy}
            onReveal={handleReveal}
            onRename={handleRename}
            onDelete={handleDelete}
          />
        ) : page === "library" ? (
          <LibraryView
            clips={clips}
            gameIcons={gameIcons}
            destinationFolder={settings.storage.destinationFolder}
            selectedGame={selectedGame}
            favoritesOnly={favoritesOnly}
            favorites={favorites}
            hasDiscordWebhook={Boolean(settings.storage.discordWebhookUrl)}
            onToggleFavorite={toggleFavorite}
            onRefresh={handleRefresh}
            onOpenClip={(c) => setActiveClipId(c.id)}
            onCopy={handleCopy}
            onCompressDiscord={handleCompressForDiscord}
            onUploadDiscord={handleUploadDiscord}
            onNativeDrag={(path) => {
              api.startNativeDrag(path).catch(() => {});
            }}
            onReveal={handleReveal}
            onRename={async (c, t) => {
              await handleRename(c, t);
            }}
            onDelete={handleDelete}
            onStartBuffer={handleStartBuffer}
            bufferRunning={status.bufferRunning}
          />
        ) : null}

        {page === "capture" && (
          <CaptureView
            settings={settings}
            status={status}
            capabilities={capabilities}
            storage={storage}
            busy={busy}
            ffmpegInstalling={ffmpegInstalling}
            ffmpegProgress={ffmpegProgress}
            onInstallFfmpeg={handleInstallFfmpeg}
            onStartBuffer={handleStartBuffer}
            onStopBuffer={handleStopBuffer}
            onSaveClip={handleSaveClip}
            onToggleManual={handleToggleManual}
            onAddBookmark={handleAddBookmark}
            onTestNotification={() => api.testNotification()}
            onOpenFolder={() => handleReveal(settings.storage.destinationFolder)}
            onGoSettings={() => setPage("settings")}
          />
        )}

        {page === "autoclip" && (
          <AutoClipView
            settings={settings}
            captureStatus={status}
            autoStatus={autoStatus}
            modelDownloads={modelDownloads}
            clips={clips}
            gameIcons={gameIcons}
            favorites={favorites}
            onToggleFavorite={toggleFavorite}
            onSaveSettings={handleSaveSettings}
            onDownloadModel={handleDownloadYamnet}
            onLoadModel={handleLoadAiModel}
            onDownloadSpeechModel={handleDownloadSpeech}
            onStartVoiceTest={handleStartVoiceTest}
            onFinishVoiceTest={handleFinishVoiceTest}
            onCancelVoiceTest={handleCancelVoiceTest}
            onSimulateTrigger={handleSimulateTrigger}
            onStartBuffer={handleStartBuffer}
            onOpenClipById={(id) => {
              setPage("library");
              setActiveClipId(id);
            }}
            onCopyClip={handleCopy}
            onDeleteClip={handleDelete}
          />
        )}

        {page === "settings" && (
          <SettingsView
            settings={settings}
            capabilities={capabilities}
            storage={storage}
            aiModels={aiModels}
            modelDownloads={modelDownloads}
            ffmpegInstalling={ffmpegInstalling}
            ffmpegProgress={ffmpegProgress}
            onInstallFfmpeg={handleInstallFfmpeg}
            onSave={handleSaveSettings}
            onInspectStorage={inspectStorage}
            onRefreshApps={refreshRunningApps}
            onRefreshAiModels={loadAiModels}
            onInstallAiModel={handleInstallAiModel}
            onLoadAiModel={handleLoadAiModel}
            onUnloadAiModel={handleUnloadAiModel}
            onDeleteAiModel={handleDeleteAiModel}
            onTestNotification={() => api.testNotification()}
            onOpenWelcome={() => setShowWelcome(true)}
          />
        )}

        {banner && (
          <div className={`app-banner ${banner.kind}`}>
            {banner.kind === "err" ? (
              <AlertTriangle size={14} />
            ) : (
              <CheckCircle2 size={14} color="#a78bfa" />
            )}
            <span>{banner.text}</span>
          </div>
        )}
      </main>
    </div>
  );
}

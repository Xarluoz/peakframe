import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  AppWindow,
  ArrowLeft,
  Bookmark,
  Check,
  ChevronUp,
  Copy,
  Download,
  Film,
  FolderOpen,
  Gamepad2,
  Headphones,
  Layers,
  Maximize,
  Mic,
  MicOff,
  PanelRight,
  Pause,
  Pencil,
  Play,
  Repeat,
  RotateCcw,
  Scissors,
  Send,
  Smartphone,
  Star,
  Trash2,
  Volume2,
  VolumeX,
  X,
} from "lucide-react";
import { api, formatBytes, formatDate, formatTimePrecise } from "../api";
import type {
  AppSettings,
  AudioLayerEdit,
  AudioMuteSegment,
  AudioTrackInfo,
  ClipEntry,
  SaveBehavior,
  TrimMode,
  TrimRequest,
} from "../types";
import { formatTriggerLabel } from "./ClipCard";
import {
  CompressSizeControl,
  formatMbValue,
  validateTargetSizeInput,
} from "./CompressSizeControl";

interface ClipPlayerViewProps {
  clip: ClipEntry;
  gameIconPath: string | null;
  gameIcons?: Record<string, string>;
  settings: AppSettings;
  favorite: boolean;
  onToggleFavorite: () => void;
  onBack: () => void;
  onTrim: (req: TrimRequest) => Promise<ClipEntry>;
  onCompressDiscord: (clip: ClipEntry, targetMb: number) => Promise<ClipEntry>;
  onUploadDiscord: (clip: ClipEntry) => Promise<void>;
  onCopy: (clip: ClipEntry) => void;
  onReveal: (path: string) => void;
  onRename: (clip: ClipEntry, newTitle: string) => Promise<ClipEntry | void>;
  onDelete: (clip: ClipEntry) => Promise<void>;
}

interface MutedSegmentItem extends AudioMuteSegment {
  id: string;
}

interface LayerEditState {
  muted: boolean;
  volume: number; // 0.0 .. 2.0
  mutedSegments: MutedSegmentItem[];
}

const DEFAULT_LAYER_EDIT: LayerEditState = {
  muted: false,
  volume: 1.0,
  mutedSegments: [],
};

type DragAction =
  | { kind: "trim-start" }
  | { kind: "trim-end" }
  | { kind: "audio-create"; anchorSecs: number; currentSecs: number; moved: boolean }
  | { kind: "audio-start"; id: string }
  | { kind: "audio-end"; id: string };

const SKELETON_HEIGHTS = [
  24, 48, 36, 70, 52, 28, 60, 82, 44, 30, 66, 74, 40, 26, 56, 78, 62, 34, 46, 68,
  50, 32, 72, 86, 54, 38, 64, 42, 30, 58, 76, 48, 34, 62, 52, 28, 44, 66, 50, 36,
];

function mergeAudioSegments(items: MutedSegmentItem[]): AudioMuteSegment[] {
  if (items.length === 0) return [];
  const sorted = [...items]
    .map((s) => ({
      startSecs: Math.min(s.startSecs, s.endSecs),
      endSecs: Math.max(s.startSecs, s.endSecs),
    }))
    .filter((s) => s.endSecs - s.startSecs >= 0.05)
    .sort((a, b) => a.startSecs - b.startSecs);

  const merged: AudioMuteSegment[] = [];
  for (const seg of sorted) {
    const last = merged[merged.length - 1];
    if (last && seg.startSecs <= last.endSecs + 0.05) {
      last.endSecs = Math.max(last.endSecs, seg.endSecs);
    } else {
      merged.push({ ...seg });
    }
  }
  return merged;
}

function isLayerModified(st: LayerEditState | undefined): boolean {
  if (!st) return false;
  return st.muted || Math.abs(st.volume - 1.0) > 0.01 || st.mutedSegments.length > 0;
}

function storageKeyForClip(clip: ClipEntry): string {
  return `peakframe:audioEdits:${clip.id}:${clip.fileSizeBytes}`;
}

function loadPersistedLayerEdits(clip: ClipEntry): Record<number, LayerEditState> {
  try {
    const raw = localStorage.getItem(storageKeyForClip(clip));
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return {};
    const out: Record<number, LayerEditState> = {};
    for (const [k, v] of Object.entries(parsed)) {
      const idx = Number(k);
      if (!Number.isInteger(idx) || idx < 0 || !v || typeof v !== "object") continue;
      const item = v as Partial<LayerEditState>;
      out[idx] = {
        muted: Boolean(item.muted),
        volume: typeof item.volume === "number" ? Math.max(0, Math.min(2, item.volume)) : 1.0,
        mutedSegments: Array.isArray(item.mutedSegments)
          ? item.mutedSegments
              .filter(
                (s) =>
                  s &&
                  typeof s.startSecs === "number" &&
                  typeof s.endSecs === "number" &&
                  s.endSecs > s.startSecs
              )
              .map((s, i) => ({
                id: typeof s.id === "string" ? s.id : `restored-${idx}-${i}`,
                startSecs: s.startSecs,
                endSecs: s.endSecs,
              }))
          : [],
      };
    }
    return out;
  } catch {
    return {};
  }
}

export function ClipPlayerView({
  clip,
  gameIconPath,
  gameIcons = {},
  settings,
  favorite,
  onToggleFavorite,
  onBack,
  onTrim,
  onCompressDiscord,
  onUploadDiscord,
  onCopy,
  onReveal,
  onRename,
  onDelete,
}: ClipPlayerViewProps) {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const soloAudioRef = useRef<HTMLAudioElement | null>(null);
  const videoTrackRef = useRef<HTMLDivElement | null>(null);
  const audioTrackRef = useRef<HTMLDivElement | null>(null);
  const layerMenuRef = useRef<HTMLDivElement | null>(null);

  const initialDur = Math.max(0.5, clip.durationMs / 1000);
  const [duration, setDuration] = useState(initialDur);
  const [currentTime, setCurrentTime] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [volume, setVolume] = useState(1);
  const [muted, setMuted] = useState(false);
  const [inspectorOpen, setInspectorOpen] = useState(true);

  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState(clip.title);

  // Trim & Multi-Layer Audio Track state
  const [startSecs, setStartSecs] = useState(0);
  const [endSecs, setEndSecs] = useState(initialDur);
  const [audioTracks, setAudioTracks] = useState<AudioTrackInfo[]>([
    { index: 0, label: clip.audioTracks >= 3 ? "Mixed Audio" : "Audio", kind: clip.audioTracks >= 3 ? "mixed" : "game" },
  ]);
  const [activeTrackIndex, setActiveTrackIndex] = useState<number>(0);
  const [layerMenuOpen, setLayerMenuOpen] = useState(false);
  const [layerEdits, setLayerEdits] = useState<Record<number, LayerEditState>>(() =>
    loadPersistedLayerEdits(clip)
  );
  const [soloActiveLayer, setSoloActiveLayer] = useState(false);
  const [soloAudioSrc, setSoloAudioSrc] = useState<string | null>(null);
  const [soloLoading, setSoloLoading] = useState(false);

  const [loopRange, setLoopRange] = useState(true);
  const [mode, setMode] = useState<TrimMode>(settings.trim.defaultMode);
  const [saveBehavior, setSaveBehavior] = useState<SaveBehavior>(settings.trim.saveBehavior);
  const [muteMic, setMuteMic] = useState(false);
  const [verticalCrop, setVerticalCrop] = useState(false);
  const [captionText, setCaptionText] = useState("");
  const [captionPosition, setCaptionPosition] = useState<"bottom" | "top" | "center">("bottom");
  const [targetSizeInput, setTargetSizeInput] = useState("");
  const [outputName, setOutputName] = useState(`${clip.title}_trim`);
  const [saving, setSaving] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [drag, setDrag] = useState<DragAction | null>(null);
  const [mediaRev, setMediaRev] = useState(0);
  const [waveformCache, setWaveformCache] = useState<Record<number, number[]>>({});
  const [waveformLoading, setWaveformLoading] = useState(true);

  // Reset per-clip state & restore persisted per-layer edits
  useEffect(() => {
    const d = Math.max(0.5, clip.durationMs / 1000);
    setDuration(d);
    setStartSecs(0);
    setEndSecs(d);
    setCurrentTime(0);
    setPlaying(false);
    setTitleDraft(clip.title);
    setOutputName(`${clip.title}_trim`);
    setEditingTitle(false);
    setVerticalCrop(false);
    setCaptionText("");
    setTargetSizeInput("");
    setActiveTrackIndex(0);
    setLayerMenuOpen(false);
    setSoloActiveLayer(false);
    setSoloAudioSrc(null);
    setLayerEdits(loadPersistedLayerEdits(clip));
    setWaveformCache({});
    setWaveformLoading(true);
  }, [clip.id, clip.title, clip.durationMs, clip.fileSizeBytes]);

  // Persist per-layer audio edits whenever modified
  useEffect(() => {
    try {
      const cleaned: Record<number, LayerEditState> = {};
      for (const [k, st] of Object.entries(layerEdits)) {
        if (isLayerModified(st)) {
          cleaned[Number(k)] = st;
        }
      }
      if (Object.keys(cleaned).length === 0) {
        localStorage.removeItem(storageKeyForClip(clip));
      } else {
        localStorage.setItem(storageKeyForClip(clip), JSON.stringify(cleaned));
      }
    } catch {
      // ignore storage quota errors
    }
  }, [layerEdits, clip]);

  // Probe audio tracks for this clip
  useEffect(() => {
    let cancelled = false;
    api
      .getClipAudioTracks(clip.id)
      .then((tracks) => {
        if (cancelled) return;
        if (tracks.length > 0) {
          setAudioTracks(tracks);
        } else {
          setAudioTracks([{ index: 0, label: "Audio", kind: "game" }]);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setAudioTracks([{ index: 0, label: "Audio", kind: "game" }]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [clip.id, clip.fileSizeBytes, mediaRev]);

  // Fetch waveform for whichever audio layer is currently selected (cached per track!)
  useEffect(() => {
    if (waveformCache[activeTrackIndex]) {
      setWaveformLoading(false);
      return;
    }
    let cancelled = false;
    setWaveformLoading(true);
    api
      .getClipWaveform(clip.id, activeTrackIndex)
      .then((res) => {
        if (!cancelled) {
          setWaveformCache((prev) => ({ ...prev, [activeTrackIndex]: res.peaks }));
          setWaveformLoading(false);
        }
      })
      .catch(() => {
        if (!cancelled) setWaveformLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [clip.id, activeTrackIndex, waveformCache]);

  // Extract individual audio track preview when Solo is toggled on
  useEffect(() => {
    if (!soloActiveLayer || activeTrackIndex === 0) {
      setSoloAudioSrc(null);
      setSoloLoading(false);
      return;
    }
    let cancelled = false;
    setSoloLoading(true);
    api
      .extractAudioTrackPreview(clip.id, activeTrackIndex)
      .then((path) => {
        if (!cancelled) {
          setSoloAudioSrc(`${convertFileSrc(path)}?v=${clip.fileSizeBytes}_${mediaRev}`);
          setSoloLoading(false);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setSoloActiveLayer(false);
          setSoloAudioSrc(null);
          setSoloLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [soloActiveLayer, activeTrackIndex, clip.id, clip.fileSizeBytes, mediaRev]);

  // Close layer picker popover on outside click
  useEffect(() => {
    if (!layerMenuOpen) return;
    const onDocDown = (e: MouseEvent) => {
      if (layerMenuRef.current && !layerMenuRef.current.contains(e.target as Node)) {
        setLayerMenuOpen(false);
      }
    };
    window.addEventListener("mousedown", onDocDown);
    return () => window.removeEventListener("mousedown", onDocDown);
  }, [layerMenuOpen]);

  const activeTrack =
    audioTracks.find((t) => t.index === activeTrackIndex) ?? audioTracks[0] ?? {
      index: 0,
      label: "Audio",
      kind: "game",
    };

  const activeEdit: LayerEditState = layerEdits[activeTrackIndex] ?? DEFAULT_LAYER_EDIT;
  const activeWaveform = waveformCache[activeTrackIndex] ?? [];

  const updateActiveLayer = (updater: (prev: LayerEditState) => LayerEditState) => {
    setLayerEdits((prev) => {
      const current = prev[activeTrackIndex] ?? DEFAULT_LAYER_EDIT;
      return {
        ...prev,
        [activeTrackIndex]: updater(current),
      };
    });
  };

  const modifiedLayerCount = useMemo(
    () => Object.values(layerEdits).filter(isLayerModified).length,
    [layerEdits]
  );

  const isUsingSoloPreview = Boolean(soloActiveLayer && activeTrackIndex > 0 && soloAudioSrc);

  // Compute live audio muting & gain preview
  const isTimeSilencedOnTrack = (trackIdx: number, t: number) => {
    const st = layerEdits[trackIdx];
    if (!st) return false;
    return st.muted || st.mutedSegments.some((s) => t >= s.startSecs && t <= s.endSecs);
  };

  const syncAudioPlayback = (t: number) => {
    const v = videoRef.current;
    const sa = soloAudioRef.current;
    if (!v) return;

    if (isUsingSoloPreview && sa) {
      v.muted = true;
      const silenced = muted || isTimeSilencedOnTrack(activeTrackIndex, t);
      sa.muted = silenced;
      sa.volume = Math.min(1, Math.max(0, volume * activeEdit.volume));
      if (Math.abs(sa.currentTime - t) > 0.18) {
        sa.currentTime = t;
      }
    } else {
      if (sa && !sa.paused) sa.pause();
      const globalMuted = isTimeSilencedOnTrack(0, t);
      const track0Vol = layerEdits[0]?.volume ?? 1.0;
      v.muted = muted || globalMuted;
      v.volume = Math.min(1, Math.max(0, volume * track0Vol));
    }
  };

  useEffect(() => {
    syncAudioPlayback(currentTime);
  });

  const videoSrc = `${convertFileSrc(clip.filePath)}?v=${clip.fileSizeBytes}_${clip.durationMs}_${mediaRev}`;

  // Global mouse move/up for video trim handles and audio segment dragging
  useEffect(() => {
    if (!drag) return;

    const getTimeFromTrack = (clientX: number, el: HTMLDivElement | null) => {
      if (!el) return 0;
      const rect = el.getBoundingClientRect();
      const ratio = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
      return ratio * duration;
    };

    const onMove = (e: MouseEvent) => {
      if (drag.kind === "trim-start") {
        const t = getTimeFromTrack(e.clientX, videoTrackRef.current);
        const clamped = Math.max(0, Math.min(t, endSecs - 0.4));
        setStartSecs(clamped);
        if (videoRef.current) videoRef.current.currentTime = clamped;
      } else if (drag.kind === "trim-end") {
        const t = getTimeFromTrack(e.clientX, videoTrackRef.current);
        const clamped = Math.min(duration, Math.max(t, startSecs + 0.4));
        setEndSecs(clamped);
      } else if (drag.kind === "audio-create") {
        const t = getTimeFromTrack(e.clientX, audioTrackRef.current);
        setDrag((prev) =>
          prev && prev.kind === "audio-create"
            ? { ...prev, currentSecs: t, moved: prev.moved || Math.abs(t - prev.anchorSecs) > 0.12 }
            : prev
        );
      } else if (drag.kind === "audio-start") {
        const t = getTimeFromTrack(e.clientX, audioTrackRef.current);
        updateActiveLayer((cur) => ({
          ...cur,
          mutedSegments: cur.mutedSegments.map((s) =>
            s.id === drag.id
              ? { ...s, startSecs: Math.max(0, Math.min(t, s.endSecs - 0.15)) }
              : s
          ),
        }));
      } else if (drag.kind === "audio-end") {
        const t = getTimeFromTrack(e.clientX, audioTrackRef.current);
        updateActiveLayer((cur) => ({
          ...cur,
          mutedSegments: cur.mutedSegments.map((s) =>
            s.id === drag.id
              ? { ...s, endSecs: Math.min(duration, Math.max(t, s.startSecs + 0.15)) }
              : s
          ),
        }));
      }
    };

    const onUp = () => {
      if (drag.kind === "audio-create") {
        if (drag.moved && Math.abs(drag.currentSecs - drag.anchorSecs) >= 0.15) {
          const s = Math.min(drag.anchorSecs, drag.currentSecs);
          const e = Math.max(drag.anchorSecs, drag.currentSecs);
          updateActiveLayer((cur) => ({
            ...cur,
            mutedSegments: [
              ...cur.mutedSegments,
              { id: `${Date.now()}-${Math.random()}`, startSecs: s, endSecs: e },
            ],
          }));
        } else if (videoRef.current) {
          videoRef.current.currentTime = drag.anchorSecs;
        }
      }
      setDrag(null);
    };

    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [drag, duration, startSecs, endSecs, activeTrackIndex]);

  const isTrimmed = startSecs > 0.05 || endSecs < duration - 0.05;

  const togglePlay = () => {
    const v = videoRef.current;
    if (!v) return;
    if (v.paused) {
      if (v.currentTime < startSecs || v.currentTime >= endSecs - 0.05) {
        v.currentTime = startSecs;
      }
      v.play().catch(() => {});
      if (isUsingSoloPreview && soloAudioRef.current) {
        soloAudioRef.current.currentTime = v.currentTime;
        soloAudioRef.current.play().catch(() => {});
      }
    } else {
      v.pause();
      if (soloAudioRef.current) soloAudioRef.current.pause();
    }
  };

  const toggleMute = () => {
    setMuted((m) => !m);
  };

  const handleVolumeChange = (val: number) => {
    setVolume(val);
    if (val > 0 && muted) setMuted(false);
  };

  const toggleFullscreen = () => {
    const el = stageRef.current;
    if (!el) return;
    if (document.fullscreenElement) {
      document.exitFullscreen().catch(() => {});
    } else {
      el.requestFullscreen().catch(() => {});
    }
  };

  const addQuickAudioCut = () => {
    const segLen = Math.min(2.5, Math.max(0.5, (endSecs - startSecs) * 0.25));
    let s = currentTime;
    let e = currentTime + segLen;
    if (e > endSecs) {
      e = endSecs;
      s = Math.max(startSecs, e - segLen);
    }
    updateActiveLayer((cur) => ({
      ...cur,
      muted: false,
      mutedSegments: [
        ...cur.mutedSegments,
        { id: `${Date.now()}-${Math.random()}`, startSecs: s, endSecs: e },
      ],
    }));
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return;
      if (e.key === "Escape") {
        if (layerMenuOpen) setLayerMenuOpen(false);
        else onBack();
      } else if (e.key === " ") {
        e.preventDefault();
        togglePlay();
      } else if (e.key === "ArrowLeft" && videoRef.current) {
        e.preventDefault();
        videoRef.current.currentTime = Math.max(0, videoRef.current.currentTime - 5);
      } else if (e.key === "ArrowRight" && videoRef.current) {
        e.preventDefault();
        videoRef.current.currentTime = Math.min(duration, videoRef.current.currentTime + 5);
      } else if (e.key.toLowerCase() === "m") {
        toggleMute();
      } else if (e.key.toLowerCase() === "f") {
        toggleFullscreen();
      } else if (e.key.toLowerCase() === "i" && videoRef.current) {
        const t = videoRef.current.currentTime;
        if (t < endSecs - 0.4) setStartSecs(t);
      } else if (e.key.toLowerCase() === "o" && videoRef.current) {
        const t = videoRef.current.currentTime;
        if (t > startSecs + 0.4) setEndSecs(t);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const commitTitle = async () => {
    const trimmed = titleDraft.trim();
    setEditingTitle(false);
    if (!trimmed || trimmed === clip.title) {
      setTitleDraft(clip.title);
      return;
    }
    await onRename(clip, trimmed);
  };

  const handleSeek = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!videoRef.current) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    const t = ratio * duration;
    videoRef.current.currentTime = t;
    if (soloAudioRef.current) soloAudioRef.current.currentTime = t;
  };

  const handleVideoTrackClick = (e: React.MouseEvent<HTMLDivElement>) => {
    if (drag || !videoTrackRef.current || !videoRef.current) return;
    const rect = videoTrackRef.current.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    const t = ratio * duration;
    videoRef.current.currentTime = t;
    if (soloAudioRef.current) soloAudioRef.current.currentTime = t;
  };

  const handleAudioTrackMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !audioTrackRef.current || activeEdit.muted) return;
    const rect = audioTrackRef.current.getBoundingClientRect();
    const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    const t = ratio * duration;
    setDrag({ kind: "audio-create", anchorSecs: t, currentSecs: t, moved: false });
  };

  const jumpToBookmark = (secs: number) => {
    if (videoRef.current) {
      const t = Math.min(duration, Math.max(0, secs));
      videoRef.current.currentTime = t;
      if (soloAudioRef.current) soloAudioRef.current.currentTime = t;
    }
  };

  const submitTrim = async () => {
    setSaving(true);
    try {
      if (saveBehavior === "overwrite" && videoRef.current) {
        videoRef.current.pause();
        videoRef.current.removeAttribute("src");
        videoRef.current.load();
        if (soloAudioRef.current) soloAudioRef.current.pause();
        await new Promise((r) => window.setTimeout(r, 150));
      }

      const payloadLayerEdits: AudioLayerEdit[] = Object.entries(layerEdits)
        .filter(([, st]) => isLayerModified(st))
        .map(([idxStr, st]) => ({
          trackIndex: Number(idxStr),
          muted: st.muted,
          volume: st.volume,
          mutedSegments: mergeAudioSegments(st.mutedSegments),
        }));

      const singleTrackAllMuted =
        audioTracks.length <= 1 && Boolean(layerEdits[0]?.muted);

      await onTrim({
        clipId: clip.id,
        startSecs,
        endSecs,
        mode,
        saveBehavior,
        muteMicTrack: muteMic,
        outputName: saveBehavior === "new_copy" ? outputName.trim() || null : null,
        verticalCrop,
        captionText: captionText.trim() || null,
        captionPosition: captionText.trim() ? captionPosition : null,
        targetSizeMb,
        mutedAudioSegments: [],
        muteAllAudio: singleTrackAllMuted,
        audioLayerEdits: singleTrackAllMuted ? [] : payloadLayerEdits,
      });

      if (saveBehavior === "overwrite") {
        localStorage.removeItem(storageKeyForClip(clip));
        setLayerEdits({});
      }
      setMediaRev((r) => r + 1);
    } finally {
      setSaving(false);
    }
  };

  const runQuickCompress = async (mb: number) => {
    setExporting(true);
    try {
      await onCompressDiscord(clip, mb);
    } finally {
      setExporting(false);
    }
  };

  const runDiscordUpload = async () => {
    setExporting(true);
    try {
      await onUploadDiscord(clip);
    } finally {
      setExporting(false);
    }
  };

  const handleDeleteClick = async () => {
    await onDelete(clip);
    onBack();
  };

  const findIconForTrack = (track: AudioTrackInfo): string | null => {
    if (track.kind === "mic" || track.kind === "mixed") return null;
    if (gameIcons[track.label]) return gameIcons[track.label];
    const low = track.label.toLowerCase();
    for (const [name, p] of Object.entries(gameIcons)) {
      if (name.toLowerCase() === low || low.includes(name.toLowerCase())) {
        return p;
      }
    }
    if (track.kind === "game" && gameIconPath) return gameIconPath;
    return null;
  };

  const renderTrackIcon = (track: AudioTrackInfo, size = 13) => {
    const iconPath = findIconForTrack(track);
    if (iconPath) {
      return (
        <img
          src={convertFileSrc(iconPath)}
          alt=""
          className="track-app-icon"
          style={{ width: size + 2, height: size + 2 }}
        />
      );
    }
    if (track.kind === "mic") return <Mic size={size} />;
    if (track.kind === "mixed") return <Layers size={size} />;
    if (track.kind === "game") return <Gamepad2 size={size} />;
    return <AppWindow size={size} />;
  };

  const selectedDuration = Math.max(0, endSecs - startSecs);
  const exportHasAudio =
    clip.audioTracks > 0 && !(audioTracks.length <= 1 && Boolean(layerEdits[0]?.muted));
  const targetSizeValidation = useMemo(
    () =>
      validateTargetSizeInput(
        targetSizeInput,
        clip.fileSizeBytes,
        Math.max(0.5, selectedDuration),
        exportHasAudio,
        true
      ),
    [targetSizeInput, clip.fileSizeBytes, selectedDuration, exportHasAudio]
  );
  const targetSizeMb = targetSizeValidation.value;
  const targetSizeError = targetSizeValidation.error;
  const estimatedSize =
    targetSizeMb !== null
      ? targetSizeMb * 1024 * 1024
      : duration > 0
        ? Math.round((clip.fileSizeBytes * selectedDuration) / duration)
        : 0;
  const playPct = duration > 0 ? (currentTime / duration) * 100 : 0;
  const startPct = duration > 0 ? (startSecs / duration) * 100 : 0;
  const endPct = duration > 0 ? (endSecs / duration) * 100 : 100;
  const bookmarks = clip.bookmarks ?? [];
  const triggerLabel = formatTriggerLabel(clip.triggerReason);
  const isEdited = Boolean(clip.edited || clip.parentClipId);

  const previewDragSeg =
    drag?.kind === "audio-create" && drag.moved
      ? {
          startSecs: Math.min(drag.anchorSecs, drag.currentSecs),
          endSecs: Math.max(drag.anchorSecs, drag.currentSecs),
        }
      : null;

  const isTimeMutedForWaveform = (sec: number) =>
    activeEdit.muted ||
    activeEdit.mutedSegments.some((s) => sec >= s.startSecs && sec <= s.endSecs) ||
    (previewDragSeg ? sec >= previewDragSeg.startSecs && sec <= previewDragSeg.endSecs : false);

  return (
    <>
      {/* Hidden synced Solo audio element */}
      {soloAudioSrc && (
        <audio
          ref={soloAudioRef}
          src={soloAudioSrc}
          preload="auto"
          style={{ display: "none" }}
        />
      )}

      {/* Clean Header */}
      <div className="page-header">
        <div className="page-title-wrap" style={{ gap: 10 }}>
          <button className="btn btn-sm btn-ghost btn-icon" onClick={onBack} title="Back (Esc)">
            <ArrowLeft size={15} />
          </button>

          {editingTitle ? (
            <div className="toolbar">
              <input
                className="input input-sm"
                autoFocus
                style={{ width: 260 }}
                value={titleDraft}
                onChange={(e) => setTitleDraft(e.target.value)}
                onBlur={commitTitle}
                onKeyDown={(e) => {
                  if (e.key === "Enter") commitTitle();
                  if (e.key === "Escape") {
                    setTitleDraft(clip.title);
                    setEditingTitle(false);
                  }
                }}
              />
              <button className="btn btn-sm btn-primary btn-icon" onMouseDown={commitTitle}>
                <Check size={13} />
              </button>
            </div>
          ) : (
            <button
              className="title-edit-btn"
              onClick={() => setEditingTitle(true)}
              title="Rename"
            >
              <span>{clip.title}</span>
              <Pencil size={12} />
            </button>
          )}

          {clip.sourceApp && (
            <span className="pill">
              {gameIconPath && (
                <img
                  src={convertFileSrc(gameIconPath)}
                  alt=""
                  style={{ width: 12, height: 12, borderRadius: 3, objectFit: "cover" }}
                />
              )}
              {clip.sourceApp}
            </span>
          )}

          {triggerLabel && <span className="pill pill-accent">{triggerLabel}</span>}

          {isEdited && (
            <span className="pill" title="Edited">
              <Scissors size={10} />
              Edited
            </span>
          )}

          {clip.height > 0 && (
            <span className="pill">
              {clip.height}p{clip.fps > 0 ? Math.round(clip.fps) : ""}
            </span>
          )}
        </div>

        <div className="toolbar">
          <button
            className={`btn btn-sm btn-icon ${favorite ? "btn-active" : "btn-ghost"}`}
            onClick={onToggleFavorite}
            title={favorite ? "Unfavorite" : "Favorite"}
          >
            <Star size={14} fill={favorite ? "currentColor" : "none"} />
          </button>
          <button className="btn btn-sm" onClick={() => onCopy(clip)}>
            <Copy size={13} />
            Copy
          </button>
          <button
            className={`btn btn-sm btn-icon ${inspectorOpen ? "btn-active" : "btn-ghost"}`}
            onClick={() => setInspectorOpen((v) => !v)}
            title={inspectorOpen ? "Hide panel" : "Show panel"}
          >
            <PanelRight size={15} />
          </button>
        </div>
      </div>

      {/* 2-Column Workspace (Center Editor + Right Export Inspector) */}
      <div className="workspace-split">
        <div className="center-pane">
          <div className="editor-stage-wrap">
            {/* Video Stage */}
            <div className="player-stage" ref={stageRef}>
              <video
                key={videoSrc}
                ref={videoRef}
                src={videoSrc}
                onClick={togglePlay}
                onLoadedMetadata={(e) => {
                  const d = e.currentTarget.duration;
                  if (Number.isFinite(d) && d > 0) {
                    setDuration(d);
                    setEndSecs(d);
                  }
                }}
                onPlay={() => {
                  setPlaying(true);
                  if (isUsingSoloPreview && soloAudioRef.current && videoRef.current) {
                    soloAudioRef.current.currentTime = videoRef.current.currentTime;
                    soloAudioRef.current.play().catch(() => {});
                  }
                }}
                onPause={() => {
                  setPlaying(false);
                  if (soloAudioRef.current) soloAudioRef.current.pause();
                }}
                onEnded={() => {
                  setPlaying(false);
                  if (soloAudioRef.current) soloAudioRef.current.pause();
                }}
                onTimeUpdate={(e) => {
                  const t = e.currentTarget.currentTime;
                  setCurrentTime(t);
                  syncAudioPlayback(t);
                  if (loopRange && playing && t >= endSecs) {
                    e.currentTarget.currentTime = startSecs;
                    if (soloAudioRef.current) soloAudioRef.current.currentTime = startSecs;
                  }
                }}
              />

              {verticalCrop && (
                <div className="crop-9x16-guide" aria-hidden>
                  <span className="crop-9x16-tag">9:16</span>
                </div>
              )}

              {captionText.trim() && (
                <div className={`caption-preview pos-${captionPosition}`}>{captionText}</div>
              )}

              {!playing && (
                <button className="stage-play-pill" onClick={togglePlay} aria-label="Play">
                  <Play size={22} fill="currentColor" />
                </button>
              )}
            </div>

            {/* Transport & Scrub Bar */}
            <div className="player-controls">
              <button
                className="btn btn-sm btn-icon btn-ghost"
                onClick={togglePlay}
                title="Play / Pause (Space)"
              >
                {playing ? <Pause size={15} /> : <Play size={15} fill="currentColor" />}
              </button>

              <span className="player-time">
                <strong>{formatTimePrecise(currentTime)}</strong> / {formatTimePrecise(duration)}
              </span>

              <div className="seek-bar" onClick={handleSeek}>
                <div className="seek-track">
                  {isTrimmed && (
                    <div
                      className="seek-trim-highlight"
                      style={{
                        left: `${startPct}%`,
                        width: `${Math.max(0, endPct - startPct)}%`,
                      }}
                    />
                  )}
                  {bookmarks.map((bm, i) => {
                    const pct =
                      duration > 0 ? Math.min(100, Math.max(0, (bm / duration) * 100)) : 0;
                    return (
                      <button
                        key={`${bm}-${i}`}
                        type="button"
                        className="bookmark-pin"
                        style={{ left: `${pct}%` }}
                        title={formatTimePrecise(bm)}
                        onClick={(e) => {
                          e.stopPropagation();
                          jumpToBookmark(bm);
                        }}
                      />
                    );
                  })}
                  <div className="seek-fill" style={{ width: `${playPct}%` }} />
                  <div className="seek-thumb" style={{ left: `${playPct}%` }} />
                </div>
              </div>

              <button
                className={`btn btn-sm btn-icon ${loopRange ? "btn-active" : "btn-ghost"}`}
                onClick={() => setLoopRange((v) => !v)}
                title="Loop range"
              >
                <Repeat size={14} />
              </button>

              <div className="volume-wrap">
                <button
                  className="btn btn-sm btn-icon btn-ghost"
                  onClick={toggleMute}
                  title="Mute preview (M)"
                >
                  {muted || volume === 0 ? <VolumeX size={14} /> : <Volume2 size={14} />}
                </button>
                <input
                  className="range-input volume-slider"
                  type="range"
                  min={0}
                  max={1}
                  step={0.05}
                  value={muted ? 0 : volume}
                  onChange={(e) => handleVolumeChange(Number(e.target.value))}
                  aria-label="Volume"
                />
              </div>

              <button
                className="btn btn-sm btn-icon btn-ghost"
                onClick={toggleFullscreen}
                title="Fullscreen (F)"
              >
                <Maximize size={14} />
              </button>
            </div>

            {/* Dual-Track Timeline: V1 Video + Multi-Layer A1 Audio */}
            <div className="timeline-card">
              <div className="timeline-header">
                <div className="timeline-readout">
                  <span>
                    In <strong>{formatTimePrecise(startSecs)}</strong>
                  </span>
                  <span>→</span>
                  <span>
                    Out <strong>{formatTimePrecise(endSecs)}</strong>
                  </span>
                  <span className="pill pill-accent">{formatTimePrecise(selectedDuration)}s</span>
                  {modifiedLayerCount > 0 && (
                    <span className="pill pill-danger">
                      {modifiedLayerCount} {modifiedLayerCount === 1 ? "layer edited" : "layers edited"}
                    </span>
                  )}
                </div>

                <div className="toolbar">
                  {bookmarks.map((bm, i) => (
                    <button
                      key={`bm-${i}`}
                      className="chip"
                      style={{ height: 24, fontSize: 11 }}
                      onClick={() => jumpToBookmark(bm)}
                      title="Jump to bookmark"
                    >
                      <Bookmark size={10} color="#f59e0b" /> {formatTimePrecise(bm)}
                    </button>
                  ))}

                  {/* Active layer volume + solo + mute segment */}
                  <div className="layer-vol-wrap" title={`${activeTrack.label} volume`}>
                    <span className="layer-vol-label">{activeTrack.label}</span>
                    <input
                      className="range-input layer-vol-slider"
                      type="range"
                      min={0}
                      max={2}
                      step={0.05}
                      disabled={activeEdit.muted}
                      value={activeEdit.muted ? 0 : activeEdit.volume}
                      onChange={(e) => {
                        const nextVol = Number(e.target.value);
                        updateActiveLayer((cur) => ({ ...cur, volume: nextVol }));
                      }}
                      aria-label={`${activeTrack.label} volume`}
                    />
                    <span className="layer-vol-pct tnum">
                      {activeEdit.muted ? "0%" : `${Math.round(activeEdit.volume * 100)}%`}
                    </span>
                  </div>

                  {activeTrackIndex > 0 && (
                    <button
                      className={`btn btn-sm btn-icon ${soloActiveLayer ? "btn-active" : "btn-ghost"}`}
                      style={{ width: 26, height: 26 }}
                      disabled={soloLoading}
                      onClick={() => setSoloActiveLayer((v) => !v)}
                      title={`Solo ${activeTrack.label}`}
                    >
                      <Headphones size={12} />
                    </button>
                  )}

                  <button
                    className="btn btn-sm btn-ghost"
                    style={{ height: 26, fontSize: 11.5 }}
                    onClick={addQuickAudioCut}
                    title={`Mute a segment of ${activeTrack.label} (or drag on the waveform)`}
                  >
                    <VolumeX size={12} />
                    Mute Segment
                  </button>

                  {isLayerModified(activeEdit) && (
                    <button
                      className="btn btn-sm btn-ghost"
                      style={{ height: 26, fontSize: 11.5 }}
                      onClick={() => updateActiveLayer(() => DEFAULT_LAYER_EDIT)}
                      title={`Reset edits on ${activeTrack.label}`}
                    >
                      Reset Layer
                    </button>
                  )}

                  <button
                    className="btn btn-sm btn-ghost"
                    style={{ height: 26, fontSize: 11.5 }}
                    onClick={() => {
                      if (currentTime < endSecs - 0.4) setStartSecs(currentTime);
                    }}
                    title="Set In (I)"
                  >
                    In
                  </button>
                  <button
                    className="btn btn-sm btn-ghost"
                    style={{ height: 26, fontSize: 11.5 }}
                    onClick={() => {
                      if (currentTime > startSecs + 0.4) setEndSecs(currentTime);
                    }}
                    title="Set Out (O)"
                  >
                    Out
                  </button>

                  {isTrimmed && (
                    <button
                      className="btn btn-sm btn-ghost btn-icon"
                      style={{ width: 26, height: 26 }}
                      onClick={() => {
                        setStartSecs(0);
                        setEndSecs(duration);
                      }}
                      title="Reset trim"
                    >
                      <RotateCcw size={12} />
                    </button>
                  )}
                </div>
              </div>

              <div className="timeline-tracks">
                {/* Track 1: Video (V1) */}
                <div className="track-row">
                  <div className="track-gutter track-gutter-wide" title="Video track">
                    <Film size={12} />
                    <span>V1</span>
                  </div>
                  <div
                    className="timeline-track timeline-track-video"
                    ref={videoTrackRef}
                    onClick={handleVideoTrackClick}
                  >
                    {startPct > 0 && (
                      <div
                        className="timeline-dim timeline-dim-left"
                        style={{ width: `${startPct}%` }}
                      />
                    )}
                    {endPct < 100 && (
                      <div
                        className="timeline-dim timeline-dim-right"
                        style={{ width: `${100 - endPct}%` }}
                      />
                    )}

                    {bookmarks.map((bm, i) => {
                      const pct =
                        duration > 0 ? Math.min(100, Math.max(0, (bm / duration) * 100)) : 0;
                      return (
                        <div
                          key={`tbm-${i}`}
                          className="timeline-bookmark-line"
                          style={{ left: `${pct}%` }}
                        />
                      );
                    })}

                    <div
                      className="timeline-range"
                      style={{
                        left: `${startPct}%`,
                        width: `${Math.max(0, endPct - startPct)}%`,
                      }}
                    />

                    <div
                      className={`timeline-handle ${drag?.kind === "trim-start" ? "dragging" : ""}`}
                      style={{ left: `${startPct}%` }}
                      onMouseDown={(e) => {
                        e.stopPropagation();
                        setDrag({ kind: "trim-start" });
                      }}
                      title="Trim start"
                    />
                    <div
                      className={`timeline-handle ${drag?.kind === "trim-end" ? "dragging" : ""}`}
                      style={{ left: `${endPct}%` }}
                      onMouseDown={(e) => {
                        e.stopPropagation();
                        setDrag({ kind: "trim-end" });
                      }}
                      title="Trim end"
                    />

                    <div className="timeline-playhead" style={{ left: `${playPct}%` }} />
                  </div>
                </div>

                {/* Track 2: Multi-Layer Audio (Layer Icon Selector + Mute + Waveform) */}
                <div className="track-row">
                  <div className="track-audio-controls" ref={layerMenuRef}>
                    {/* Layer Selector Icon Button (left of Mute) */}
                    <button
                      type="button"
                      className={`track-layer-btn ${layerMenuOpen ? "open" : ""} ${
                        modifiedLayerCount > 0 ? "has-edits" : ""
                      }`}
                      onClick={() => setLayerMenuOpen((v) => !v)}
                      title={`Audio layer: ${activeTrack.label} (click to switch)`}
                      aria-label={`Select audio layer (${activeTrack.label})`}
                    >
                      {renderTrackIcon(activeTrack, 13)}
                      {audioTracks.length > 1 && <ChevronUp size={10} className="track-layer-caret" />}
                    </button>

                    {/* Mute Active Layer Button */}
                    <button
                      type="button"
                      className={`track-mute-btn ${activeEdit.muted ? "muted" : ""}`}
                      onClick={() => updateActiveLayer((cur) => ({ ...cur, muted: !cur.muted }))}
                      title={
                        activeEdit.muted
                          ? `Unmute ${activeTrack.label}`
                          : `Mute ${activeTrack.label}`
                      }
                      aria-label={
                        activeEdit.muted
                          ? `Unmute ${activeTrack.label}`
                          : `Mute ${activeTrack.label}`
                      }
                    >
                      {activeEdit.muted ? <VolumeX size={13} /> : <Volume2 size={13} />}
                    </button>

                    {/* Audio Layer Switcher Popover */}
                    {layerMenuOpen && (
                      <div className="audio-layer-popover" role="menu">
                        <div className="audio-layer-popover-head">Audio Layers</div>
                        {audioTracks.map((tr) => {
                          const st = layerEdits[tr.index];
                          const isCurrent = tr.index === activeTrackIndex;
                          const edited = isLayerModified(st);
                          return (
                            <button
                              key={tr.index}
                              type="button"
                              role="menuitem"
                              className={`audio-layer-option ${isCurrent ? "active" : ""}`}
                              onClick={() => {
                                setActiveTrackIndex(tr.index);
                                if (tr.index === 0) setSoloActiveLayer(false);
                                setLayerMenuOpen(false);
                              }}
                            >
                              <span className="audio-layer-option-icon">
                                {renderTrackIcon(tr, 13)}
                              </span>
                              <span className="audio-layer-option-name">{tr.label}</span>
                              <span className="audio-layer-option-badges">
                                {st?.muted ? (
                                  <span className="pill pill-danger">Muted</span>
                                ) : (
                                  <>
                                    {st && Math.abs(st.volume - 1.0) > 0.01 && (
                                      <span className="pill tnum">
                                        {Math.round(st.volume * 100)}%
                                      </span>
                                    )}
                                    {st && st.mutedSegments.length > 0 && (
                                      <span className="pill pill-danger tnum">
                                        {st.mutedSegments.length} cut
                                      </span>
                                    )}
                                  </>
                                )}
                                {!edited && isCurrent && <Check size={12} color="#a78bfa" />}
                              </span>
                            </button>
                          );
                        })}
                      </div>
                    )}
                  </div>

                  <div
                    className={`timeline-track timeline-track-audio ${
                      activeEdit.muted ? "audio-muted-all" : ""
                    }`}
                    ref={audioTrackRef}
                    onMouseDown={handleAudioTrackMouseDown}
                    title={`Drag across ${activeTrack.label} waveform to mute a segment`}
                  >
                    {/* Waveform Bars */}
                    <div className="waveform-bars" aria-hidden>
                      {waveformLoading
                        ? SKELETON_HEIGHTS.map((h, idx) => (
                            <span
                              key={idx}
                              className="waveform-bar skeleton-bar"
                              style={{ height: `${h}%` }}
                            />
                          ))
                        : activeWaveform.map((pk, idx) => {
                            const frac = idx / Math.max(1, activeWaveform.length);
                            const pct = frac * 100;
                            const sec = frac * duration;
                            const inTrim = pct >= startPct && pct <= endPct;
                            const silenced = isTimeMutedForWaveform(sec);
                            const scaledH = Math.min(
                              100,
                              Math.max(10, Math.round(pk * 100 * activeEdit.volume))
                            );
                            return (
                              <span
                                key={idx}
                                className={`waveform-bar ${
                                  silenced ? "silenced" : inTrim ? "in-range" : ""
                                }`}
                                style={{ height: silenced ? "10%" : `${scaledH}%` }}
                              />
                            );
                          })}
                    </div>

                    {/* Outside-trim dimmed masks */}
                    {startPct > 0 && (
                      <div
                        className="timeline-dim timeline-dim-left"
                        style={{ width: `${startPct}%` }}
                      />
                    )}
                    {endPct < 100 && (
                      <div
                        className="timeline-dim timeline-dim-right"
                        style={{ width: `${100 - endPct}%` }}
                      />
                    )}

                    {/* Committed Muted Audio Segments for Active Layer */}
                    {!activeEdit.muted &&
                      activeEdit.mutedSegments.map((seg) => {
                        const l = duration > 0 ? (seg.startSecs / duration) * 100 : 0;
                        const w =
                          duration > 0 ? ((seg.endSecs - seg.startSecs) / duration) * 100 : 0;
                        return (
                          <div
                            key={seg.id}
                            className="audio-mute-seg"
                            style={{ left: `${l}%`, width: `${Math.max(0.8, w)}%` }}
                            onMouseDown={(e) => e.stopPropagation()}
                            title={`Muted ${formatTimePrecise(seg.startSecs)} – ${formatTimePrecise(seg.endSecs)}`}
                          >
                            <div
                              className="audio-seg-edge left"
                              onMouseDown={(e) => {
                                e.stopPropagation();
                                setDrag({ kind: "audio-start", id: seg.id });
                              }}
                            />
                            <VolumeX size={11} className="audio-seg-icon" />
                            <button
                              type="button"
                              className="audio-seg-remove"
                              onClick={(e) => {
                                e.stopPropagation();
                                updateActiveLayer((cur) => ({
                                  ...cur,
                                  mutedSegments: cur.mutedSegments.filter((x) => x.id !== seg.id),
                                }));
                              }}
                              title="Remove audio cut"
                              aria-label="Remove audio cut"
                            >
                              <X size={10} />
                            </button>
                            <div
                              className="audio-seg-edge right"
                              onMouseDown={(e) => {
                                e.stopPropagation();
                                setDrag({ kind: "audio-end", id: seg.id });
                              }}
                            />
                          </div>
                        );
                      })}

                    {/* Live Drag Selection Preview */}
                    {previewDragSeg && (
                      <div
                        className="audio-mute-seg preview"
                        style={{
                          left: `${(previewDragSeg.startSecs / duration) * 100}%`,
                          width: `${((previewDragSeg.endSecs - previewDragSeg.startSecs) / duration) * 100}%`,
                        }}
                      />
                    )}

                    {/* Playhead synced with V1 */}
                    <div
                      className="timeline-playhead timeline-playhead-sub"
                      style={{ left: `${playPct}%` }}
                    />
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        {/* Zone 3: Right Export & Share Inspector */}
        {inspectorOpen && (
          <aside className="inspector-pane">
            {/* Grouped Export Controls */}
            <div className="inspector-section">
              <div className="inspector-heading">
                <span>Export</span>
                <span className="tnum">~{formatBytes(estimatedSize)}</span>
              </div>

              <button
                className="btn btn-primary full-width"
                disabled={saving || selectedDuration < 0.3 || Boolean(targetSizeError)}
                onClick={submitTrim}
              >
                <Download size={14} />
                {saving ? "Exporting..." : "Export Clip"}
              </button>

              <div className="action-row-2">
                <button
                  className={`btn btn-sm ${verticalCrop ? "btn-active" : ""}`}
                  onClick={() => setVerticalCrop((v) => !v)}
                >
                  <Smartphone size={13} />
                  9:16
                </button>
                {clip.hasSeparateMicTrack ? (
                  <button
                    className={`btn btn-sm ${muteMic ? "btn-danger-solid" : ""}`}
                    onClick={() => setMuteMic((v) => !v)}
                  >
                    <MicOff size={13} />
                    {muteMic ? "Mic Off" : "Mute Mic"}
                  </button>
                ) : (
                  <button
                    className={`btn btn-sm ${loopRange ? "btn-active" : ""}`}
                    onClick={() => setLoopRange((v) => !v)}
                  >
                    <Repeat size={13} />
                    Loop
                  </button>
                )}
              </div>

              <div className="field">
                <label>Save</label>
                <select
                  className="select select-sm"
                  value={saveBehavior}
                  onChange={(e) => setSaveBehavior(e.target.value as SaveBehavior)}
                >
                  <option value="new_copy">New Copy</option>
                  <option value="overwrite">Overwrite Original</option>
                </select>
              </div>

              {saveBehavior === "new_copy" && (
                <div className="field">
                  <label>Name</label>
                  <input
                    className="input input-sm"
                    value={outputName}
                    onChange={(e) => setOutputName(e.target.value)}
                    placeholder={`${clip.title}_trim`}
                  />
                </div>
              )}

              <div className="action-row-2">
                <div className="field">
                  <label>Mode</label>
                  <select
                    className="select select-sm"
                    value={mode}
                    onChange={(e) => setMode(e.target.value as TrimMode)}
                  >
                    <option value="lossless_fast">Fast</option>
                    <option value="accurate_reencode">Accurate</option>
                  </select>
                </div>

                <div className="field">
                  <label>Target Size</label>
                  <div className={`input-unit-wrap ${targetSizeError ? "has-error" : ""}`}>
                    <input
                      className="input input-sm"
                      type="text"
                      inputMode="decimal"
                      value={targetSizeInput}
                      onChange={(e) => setTargetSizeInput(e.target.value)}
                      placeholder={
                        clip.fileSizeBytes > 0
                          ? `< ${formatMbValue(targetSizeValidation.originalMb)}`
                          : "Original"
                      }
                      title={
                        clip.fileSizeBytes > 0
                          ? `Leave blank for original size, or enter a target smaller than ${formatMbValue(targetSizeValidation.originalMb)} MB`
                          : "Leave blank for original size"
                      }
                    />
                    <span className="input-unit">MB</span>
                  </div>
                </div>
              </div>

              {targetSizeError ? (
                <div className="field-error">{targetSizeError}</div>
              ) : targetSizeMb !== null ? (
                <div className="field-hint">
                  Compress export to ≤ {formatMbValue(targetSizeMb)} MB
                </div>
              ) : null}

              <div className="field">
                <label>Caption</label>
                <input
                  className="input input-sm"
                  value={captionText}
                  onChange={(e) => setCaptionText(e.target.value)}
                  placeholder="Optional text overlay..."
                />
              </div>

              {captionText.trim() && (
                <div className="chip-row">
                  {(["top", "center", "bottom"] as const).map((pos) => (
                    <button
                      key={pos}
                      type="button"
                      className={`chip ${captionPosition === pos ? "active" : ""}`}
                      style={{ flex: 1, textTransform: "capitalize" }}
                      onClick={() => setCaptionPosition(pos)}
                    >
                      {pos}
                    </button>
                  ))}
                </div>
              )}
            </div>

            {/* Share Section */}
            <div className="inspector-section">
              <div className="inspector-heading">
                <span>Share</span>
              </div>
              <div className="action-stack">
                <button className="btn btn-sm full-width" onClick={() => onCopy(clip)}>
                  <Copy size={13} />
                  Copy File
                </button>
                <CompressSizeControl
                  clipId={clip.id}
                  originalBytes={clip.fileSizeBytes}
                  durationMs={clip.durationMs}
                  hasAudio={clip.audioTracks > 0}
                  disabled={exporting}
                  onCompress={runQuickCompress}
                />
                <button
                  className="btn btn-sm full-width"
                  disabled={exporting}
                  onClick={runDiscordUpload}
                  title={
                    settings.storage.discordWebhookUrl
                      ? "Upload to Discord"
                      : "Set Webhook URL in Settings → Storage"
                  }
                >
                  <Send size={13} />
                  {exporting ? "Uploading..." : "Discord Webhook"}
                </button>
              </div>
            </div>

            {/* File Details & Utility */}
            <div className="inspector-section">
              <div className="inspector-heading">
                <span>Info</span>
              </div>
              <div className="specs-grid">
                <div className="spec-cell">
                  <div className="spec-label">Size</div>
                  <div className="spec-value">{formatBytes(clip.fileSizeBytes)}</div>
                </div>
                <div className="spec-cell">
                  <div className="spec-label">Audio</div>
                  <div className="spec-value">
                    {audioTracks.length > 1 ? `${audioTracks.length} layers` : "Stereo"}
                  </div>
                </div>
              </div>
              <div className="field-hint">{formatDate(clip.createdAt)}</div>
              <div className="action-row-2">
                <button className="btn btn-sm" onClick={() => onReveal(clip.filePath)}>
                  <FolderOpen size={13} />
                  Folder
                </button>
                <button className="btn btn-sm btn-danger" onClick={handleDeleteClick}>
                  <Trash2 size={13} />
                  Delete
                </button>
              </div>
            </div>
          </aside>
        )}
      </div>
    </>
  );
}

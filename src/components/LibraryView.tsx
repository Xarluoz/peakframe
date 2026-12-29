import { useEffect, useMemo, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import {
  Check,
  Copy,
  FileDown,
  Film,
  FolderOpen,
  PanelRight,
  Pencil,
  Play,
  RefreshCw,
  Scissors,
  Search,
  Send,
  Star,
  Trash2,
} from "lucide-react";
import { formatBytes, formatDate, formatDuration } from "../api";
import type { ClipEntry } from "../types";
import { ClipCard, formatTriggerLabel } from "./ClipCard";

interface LibraryViewProps {
  clips: ClipEntry[];
  gameIcons: Record<string, string>;
  destinationFolder: string;
  selectedGame: string | null;
  favoritesOnly: boolean;
  favorites: Set<string>;
  hasDiscordWebhook: boolean;
  onToggleFavorite: (clipId: string) => void;
  onRefresh: () => void;
  onOpenClip: (clip: ClipEntry) => void;
  onCopy: (clip: ClipEntry) => void;
  onCompressDiscord: (clip: ClipEntry, targetMb: number) => Promise<ClipEntry>;
  onUploadDiscord: (clip: ClipEntry) => Promise<void>;
  onNativeDrag: (path: string) => void;
  onReveal: (path: string) => void;
  onRename: (clip: ClipEntry, newTitle: string) => Promise<void>;
  onDelete: (clip: ClipEntry) => Promise<void>;
  onStartBuffer: () => void;
  bufferRunning: boolean;
}

type SortKey = "newest" | "oldest" | "longest" | "largest" | "name";

export function LibraryView({
  clips,
  gameIcons,
  destinationFolder,
  selectedGame,
  favoritesOnly,
  favorites,
  hasDiscordWebhook,
  onToggleFavorite,
  onRefresh,
  onOpenClip,
  onCopy,
  onCompressDiscord,
  onUploadDiscord,
  onNativeDrag,
  onReveal,
  onRename,
  onDelete,
  onStartBuffer,
  bufferRunning,
}: LibraryViewProps) {
  const [query, setQuery] = useState("");
  const [sort, setSort] = useState<SortKey>("newest");
  const [inspectorOpen, setInspectorOpen] = useState(true);
  const [selectedClipId, setSelectedClipId] = useState<string | null>(null);
  const [editingTitle, setEditingTitle] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const [exporting, setExporting] = useState(false);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    let list = clips;

    if (favoritesOnly) {
      list = list.filter((c) => favorites.has(c.id));
    } else if (selectedGame) {
      list = list.filter((c) => (c.sourceApp?.trim() || "Other") === selectedGame);
    }

    if (q) {
      list = list.filter(
        (c) =>
          c.title.toLowerCase().includes(q) ||
          (c.sourceApp ?? "").toLowerCase().includes(q)
      );
    }

    const sorted = [...list];
    sorted.sort((a, b) => {
      switch (sort) {
        case "oldest":
          return a.createdAt.localeCompare(b.createdAt);
        case "longest":
          return b.durationMs - a.durationMs;
        case "largest":
          return b.fileSizeBytes - a.fileSizeBytes;
        case "name":
          return a.title.localeCompare(b.title);
        default:
          return b.createdAt.localeCompare(a.createdAt);
      }
    });
    return sorted;
  }, [clips, query, sort, selectedGame, favoritesOnly, favorites]);

  const inspectedClip = useMemo(() => {
    if (filtered.length === 0) return null;
    if (selectedClipId) {
      const found = filtered.find((c) => c.id === selectedClipId);
      if (found) return found;
    }
    return filtered[0];
  }, [filtered, selectedClipId]);

  useEffect(() => {
    setEditingTitle(false);
    setTitleDraft(inspectedClip?.title ?? "");
  }, [inspectedClip?.id, inspectedClip?.title]);

  const commitRename = async () => {
    if (!inspectedClip) return;
    const trimmed = titleDraft.trim();
    setEditingTitle(false);
    if (!trimmed || trimmed === inspectedClip.title) {
      setTitleDraft(inspectedClip.title);
      return;
    }
    await onRename(inspectedClip, trimmed);
  };

  const handleCompress = async (mb: number) => {
    if (!inspectedClip) return;
    setExporting(true);
    try {
      await onCompressDiscord(inspectedClip, mb);
    } finally {
      setExporting(false);
    }
  };

  const handleUpload = async () => {
    if (!inspectedClip) return;
    setExporting(true);
    try {
      await onUploadDiscord(inspectedClip);
    } finally {
      setExporting(false);
    }
  };

  const headerTitle = favoritesOnly ? "Favorites" : selectedGame ?? "All Clips";
  const headerIcon = selectedGame ? gameIcons[selectedGame] : null;

  return (
    <>
      <div className="page-header">
        <div className="page-title-wrap">
          {headerIcon && (
            <img
              src={convertFileSrc(headerIcon)}
              alt=""
              style={{ width: 20, height: 20, borderRadius: 5, objectFit: "cover" }}
            />
          )}
          <h1 className="page-title">{headerTitle}</h1>
          <span className="page-count">{filtered.length}</span>
        </div>

        <div className="toolbar">
          <div className="search-wrap">
            <Search size={13} />
            <input
              className="input"
              placeholder="Search..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>

          <select
            className="select select-sm"
            value={sort}
            onChange={(e) => setSort(e.target.value as SortKey)}
            aria-label="Sort clips"
          >
            <option value="newest">Newest</option>
            <option value="oldest">Oldest</option>
            <option value="longest">Longest</option>
            <option value="largest">Largest</option>
            <option value="name">Name</option>
          </select>

          <button
            className="btn btn-sm btn-icon btn-ghost"
            onClick={() => onReveal(destinationFolder)}
            title="Open clips folder"
            aria-label="Open clips folder"
          >
            <FolderOpen size={15} />
          </button>

          <button
            className="btn btn-sm btn-icon btn-ghost"
            onClick={onRefresh}
            title="Refresh"
            aria-label="Refresh"
          >
            <RefreshCw size={15} />
          </button>

          {filtered.length > 0 && (
            <button
              className={`btn btn-sm btn-icon ${inspectorOpen ? "btn-active" : "btn-ghost"}`}
              onClick={() => setInspectorOpen((v) => !v)}
              title={inspectorOpen ? "Hide inspector" : "Show inspector"}
              aria-label="Toggle inspector"
            >
              <PanelRight size={15} />
            </button>
          )}
        </div>
      </div>

      <div className="workspace-split">
        <div className="center-pane">
          <div className="page-scroll">
            {clips.length === 0 ? (
              <div className="empty-state">
                <Film size={32} color="#64748b" />
                <h3>No clips yet</h3>
                <p>Start the buffer and press your save hotkey.</p>
                {!bufferRunning && (
                  <button className="btn btn-primary" onClick={onStartBuffer}>
                    Start Buffer
                  </button>
                )}
              </div>
            ) : filtered.length === 0 ? (
              <div className="empty-state">
                <Film size={32} color="#64748b" />
                <h3>No clips found</h3>
                <p>{favoritesOnly ? "Star a clip to pin it here." : "Try another search."}</p>
              </div>
            ) : (
              <div className="clip-grid">
                {filtered.map((clip) => (
                  <ClipCard
                    key={clip.id}
                    clip={clip}
                    gameIconPath={clip.sourceApp ? gameIcons[clip.sourceApp] : null}
                    selected={inspectorOpen && inspectedClip?.id === clip.id}
                    favorite={favorites.has(clip.id)}
                    onOpen={onOpenClip}
                    onSelect={(c) => {
                      setSelectedClipId(c.id);
                      setInspectorOpen(true);
                    }}
                    onCopy={onCopy}
                    onToggleFavorite={onToggleFavorite}
                    onDelete={onDelete}
                    onNativeDrag={onNativeDrag}
                  />
                ))}
              </div>
            )}
          </div>
        </div>

        {/* Zone 3: Compact Inspector & Share Panel */}
        {inspectorOpen && inspectedClip && (
          <aside className="inspector-pane">
            <div className="inspector-section">
              <div
                className="inspector-preview"
                onClick={() => onOpenClip(inspectedClip)}
                role="button"
                tabIndex={0}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    onOpenClip(inspectedClip);
                  }
                }}
              >
                {inspectedClip.thumbnailPath ? (
                  <img
                    src={`${convertFileSrc(inspectedClip.thumbnailPath)}?v=${inspectedClip.fileSizeBytes}_${inspectedClip.durationMs}`}
                    alt={inspectedClip.title}
                  />
                ) : (
                  <div className="clip-thumb-fallback">
                    <Film size={26} />
                  </div>
                )}
                <div className="inspector-play-overlay">
                  <div className="play-circle">
                    <Play size={16} fill="currentColor" />
                  </div>
                </div>
              </div>

              {editingTitle ? (
                <div className="toolbar">
                  <input
                    className="input input-sm"
                    style={{ flex: 1, minWidth: 0 }}
                    autoFocus
                    value={titleDraft}
                    onChange={(e) => setTitleDraft(e.target.value)}
                    onBlur={commitRename}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") commitRename();
                      if (e.key === "Escape") {
                        setTitleDraft(inspectedClip.title);
                        setEditingTitle(false);
                      }
                    }}
                  />
                  <button
                    className="btn btn-sm btn-primary btn-icon"
                    onMouseDown={commitRename}
                    aria-label="Save name"
                  >
                    <Check size={13} />
                  </button>
                </div>
              ) : (
                <button
                  className="title-edit-btn"
                  onClick={() => setEditingTitle(true)}
                  title="Rename"
                >
                  <span>{inspectedClip.title}</span>
                  <Pencil size={12} />
                </button>
              )}

              <div className="toolbar" style={{ flexWrap: "wrap" }}>
                {inspectedClip.sourceApp && (
                  <span className="pill">{inspectedClip.sourceApp}</span>
                )}
                {formatTriggerLabel(inspectedClip.triggerReason) && (
                  <span className="pill pill-accent">
                    {formatTriggerLabel(inspectedClip.triggerReason)}
                  </span>
                )}
                {(inspectedClip.edited || inspectedClip.parentClipId) && (
                  <span className="pill" title="Edited">
                    <Scissors size={10} />
                    Edited
                  </span>
                )}
              </div>
            </div>

            <div className="inspector-section">
              <div className="inspector-heading">
                <span>Share</span>
              </div>
              <div className="action-stack">
                <button
                  className="btn btn-primary full-width"
                  onClick={() => onCopy(inspectedClip)}
                >
                  <Copy size={14} />
                  Copy Clip
                </button>

                <button
                  className="btn full-width"
                  onClick={() => onOpenClip(inspectedClip)}
                >
                  <Scissors size={14} />
                  Trim & Edit
                </button>

                <div className="action-row-2">
                  <button
                    className="btn btn-sm"
                    disabled={exporting}
                    onClick={() => handleCompress(10)}
                    title="Compress under 10 MB"
                  >
                    <FileDown size={13} />
                    &lt;10 MB
                  </button>
                  <button
                    className="btn btn-sm"
                    disabled={exporting}
                    onClick={() => handleCompress(25)}
                    title="Compress under 25 MB"
                  >
                    <FileDown size={13} />
                    &lt;25 MB
                  </button>
                </div>

                {hasDiscordWebhook && (
                  <button
                    className="btn btn-sm full-width"
                    disabled={exporting}
                    onClick={handleUpload}
                  >
                    <Send size={13} />
                    {exporting ? "Uploading..." : "Send to Discord"}
                  </button>
                )}
              </div>
            </div>

            <div className="inspector-section">
              <div className="inspector-heading">
                <span>Details</span>
              </div>
              <div className="specs-grid">
                <div className="spec-cell">
                  <div className="spec-label">Duration</div>
                  <div className="spec-value">{formatDuration(inspectedClip.durationMs)}</div>
                </div>
                <div className="spec-cell">
                  <div className="spec-label">Size</div>
                  <div className="spec-value">{formatBytes(inspectedClip.fileSizeBytes)}</div>
                </div>
                <div className="spec-cell">
                  <div className="spec-label">Video</div>
                  <div className="spec-value">
                    {inspectedClip.height > 0
                      ? `${inspectedClip.height}p · ${Math.round(inspectedClip.fps)} FPS`
                      : "—"}
                  </div>
                </div>
                <div className="spec-cell">
                  <div className="spec-label">Audio</div>
                  <div className="spec-value">
                    {inspectedClip.audioTracks > 1
                      ? `${inspectedClip.audioTracks} tracks`
                      : "Stereo"}
                  </div>
                </div>
              </div>
              <div className="field-hint">{formatDate(inspectedClip.createdAt)}</div>
            </div>

            <div className="inspector-section">
              <div className="action-row-2">
                <button
                  className={`btn btn-sm ${favorites.has(inspectedClip.id) ? "btn-active" : ""}`}
                  onClick={() => onToggleFavorite(inspectedClip.id)}
                >
                  <Star
                    size={13}
                    fill={favorites.has(inspectedClip.id) ? "currentColor" : "none"}
                  />
                  {favorites.has(inspectedClip.id) ? "Starred" : "Star"}
                </button>
                <button
                  className="btn btn-sm"
                  onClick={() => onReveal(inspectedClip.filePath)}
                >
                  <FolderOpen size={13} />
                  Folder
                </button>
              </div>
              <button
                className="btn btn-sm btn-danger full-width"
                onClick={() => onDelete(inspectedClip)}
              >
                <Trash2 size={13} />
                Delete
              </button>
            </div>
          </aside>
        )}
      </div>
    </>
  );
}

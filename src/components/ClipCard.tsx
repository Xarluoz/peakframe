import { useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { Copy, Film, Scissors, Star, Trash2 } from "lucide-react";
import { formatBytes, formatDate, formatDuration } from "../api";
import type { ClipEntry } from "../types";

interface ClipCardProps {
  clip: ClipEntry;
  gameIconPath?: string | null;
  selected?: boolean;
  favorite: boolean;
  triggerBadge?: string | null;
  onOpen: (clip: ClipEntry) => void;
  onSelect?: (clip: ClipEntry) => void;
  onCopy: (clip: ClipEntry) => void;
  onToggleFavorite: (clipId: string) => void;
  onDelete: (clip: ClipEntry) => void;
  onNativeDrag?: (path: string) => void;
}

export function formatTriggerLabel(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const cleaned = raw.replace(/^Auto\s*[·:-]\s*/i, "").trim();
  if (!cleaned) return null;
  const low = cleaned.toLowerCase();
  if (low === "voice command") return "Voice Command";
  if (low === "voice hype") return "Hype";
  return cleaned;
}

export function ClipCard({
  clip,
  gameIconPath,
  selected = false,
  favorite,
  triggerBadge,
  onOpen,
  onSelect,
  onCopy,
  onToggleFavorite,
  onDelete,
  onNativeDrag,
}: ClipCardProps) {
  const [imgLoaded, setImgLoaded] = useState(!clip.thumbnailPath);
  const [hoverPreview, setHoverPreview] = useState(false);
  const [videoReady, setVideoReady] = useState(false);
  const hoverTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (hoverTimerRef.current) window.clearTimeout(hoverTimerRef.current);
    };
  }, []);

  const handleMouseEnter = () => {
    hoverTimerRef.current = window.setTimeout(() => {
      setHoverPreview(true);
    }, 320);
  };

  const handleMouseLeave = () => {
    if (hoverTimerRef.current) {
      window.clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
    setHoverPreview(false);
    setVideoReady(false);
  };

  const thumbSrc = clip.thumbnailPath
    ? `${convertFileSrc(clip.thumbnailPath)}?v=${clip.fileSizeBytes}_${clip.durationMs}`
    : null;
  const videoSrc = `${convertFileSrc(clip.filePath)}?v=${clip.fileSizeBytes}_${clip.durationMs}`;
  const triggerLabel = formatTriggerLabel(triggerBadge ?? clip.triggerReason);
  const isEdited = Boolean(clip.edited || clip.parentClipId);

  return (
    <article
      className={`clip-card ${selected ? "selected" : ""}`}
      draggable={Boolean(onNativeDrag)}
      onDragStart={(e) => {
        if (!onNativeDrag) return;
        e.preventDefault();
        onNativeDrag(clip.filePath);
      }}
      onMouseEnter={handleMouseEnter}
      onMouseLeave={handleMouseLeave}
    >
      <div
        className="clip-thumb"
        onClick={() => onOpen(clip)}
        role="button"
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            onOpen(clip);
          }
        }}
        aria-label={`Open ${clip.title}`}
      >
        {thumbSrc ? (
          <>
            {!imgLoaded && <div className="skeleton clip-thumb-skeleton" />}
            <img
              className="clip-thumb-img"
              src={thumbSrc}
              alt={clip.title}
              loading="lazy"
              onLoad={() => setImgLoaded(true)}
              onError={() => setImgLoaded(true)}
            />
          </>
        ) : (
          <div className="clip-thumb-fallback">
            <Film size={28} />
          </div>
        )}

        {hoverPreview && (
          <video
            className={`clip-thumb-video ${videoReady ? "ready" : ""}`}
            src={videoSrc}
            muted
            autoPlay
            loop
            playsInline
            preload="metadata"
            onCanPlay={() => setVideoReady(true)}
          />
        )}

        {videoReady && <div className="clip-preview-bar" aria-hidden />}

        {/* Quick actions appearing on hover */}
        <div
          className={`clip-quick-actions ${favorite ? "has-fav" : ""}`}
          onClick={(e) => e.stopPropagation()}
        >
          <button
            type="button"
            className="quick-icon-btn"
            onClick={() => onCopy(clip)}
            title="Copy file"
            aria-label="Copy file"
          >
            <Copy size={13} />
          </button>
          <button
            type="button"
            className={`quick-icon-btn ${favorite ? "fav-active" : ""}`}
            onClick={() => onToggleFavorite(clip.id)}
            title={favorite ? "Unfavorite" : "Favorite"}
            aria-label={favorite ? "Unfavorite" : "Favorite"}
          >
            <Star size={13} fill={favorite ? "currentColor" : "none"} />
          </button>
          <button
            type="button"
            className="quick-icon-btn danger"
            onClick={() => onDelete(clip)}
            title="Delete"
            aria-label="Delete"
          >
            <Trash2 size={13} />
          </button>
        </div>

        {/* Bottom gradient overlay: game badge + capture trigger label + duration */}
        <div className="clip-thumb-gradient">
          <div className="thumb-badges-left">
            {clip.sourceApp && (
              <span className="thumb-game-badge">
                {gameIconPath && (
                  <img
                    className="thumb-game-icon"
                    src={convertFileSrc(gameIconPath)}
                    alt=""
                  />
                )}
                <span>{clip.sourceApp}</span>
              </span>
            )}
            {triggerLabel && (
              <span className="thumb-trigger-badge" title={triggerBadge ?? clip.triggerReason ?? undefined}>
                {triggerLabel}
              </span>
            )}
          </div>
          <span className="thumb-duration">{formatDuration(clip.durationMs)}</span>
        </div>
      </div>

      {/* Minimal footer: click to inspect, double-click to open */}
      <div
        className="clip-footer"
        onClick={() => (onSelect ? onSelect(clip) : onOpen(clip))}
        onDoubleClick={() => onOpen(clip)}
      >
        <div className="clip-title-row">
          <div className="clip-title" title={clip.title}>
            {clip.title}
          </div>
          {isEdited && (
            <span className="clip-edited-icon" title="Edited" aria-label="Edited">
              <Scissors size={12} />
            </span>
          )}
        </div>
        <div className="clip-meta">
          {clip.height > 0 && (
            <>
              <span>
                {clip.height}p{clip.fps > 0 ? Math.round(clip.fps) : ""}
              </span>
              <span className="clip-meta-dot">·</span>
            </>
          )}
          <span>{formatBytes(clip.fileSizeBytes)}</span>
          <span className="clip-meta-dot">·</span>
          <span>{formatDate(clip.createdAt)}</span>
        </div>
      </div>
    </article>
  );
}

use crate::ffmpeg;
use crate::models::ClipEntry;
use crate::settings;
use chrono::{DateTime, Local};
use rusqlite::{params, Connection};
use std::fs;
use std::path::Path;
use uuid::Uuid;

pub struct ClipDb {
    conn: Connection,
}

impl ClipDb {
    pub fn open() -> Result<Self, String> {
        let path = settings::db_path();
        let conn = Connection::open(path).map_err(|e| format!("SQLite open error: {e}"))?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<(), String> {
        self.conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS clips (
                    id TEXT PRIMARY KEY,
                    file_path TEXT UNIQUE NOT NULL,
                    thumbnail_path TEXT,
                    title TEXT NOT NULL,
                    source_app TEXT,
                    duration_ms INTEGER NOT NULL DEFAULT 0,
                    file_size_bytes INTEGER NOT NULL DEFAULT 0,
                    width INTEGER NOT NULL DEFAULT 0,
                    height INTEGER NOT NULL DEFAULT 0,
                    fps REAL NOT NULL DEFAULT 0,
                    audio_tracks INTEGER NOT NULL DEFAULT 0,
                    has_separate_mic_track INTEGER NOT NULL DEFAULT 0,
                    parent_clip_id TEXT,
                    trigger_reason TEXT,
                    bookmarks_json TEXT,
                    edited INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );
                CREATE INDEX IF NOT EXISTS idx_clips_created_at ON clips(created_at DESC);
                CREATE TABLE IF NOT EXISTS game_icons (
                    game_name TEXT PRIMARY KEY,
                    icon_path TEXT NOT NULL
                );",
            )
            .map_err(|e| format!("SQLite schema error: {e}"))?;
        // Upgrade older databases cleanly
        let _ = self
            .conn
            .execute("ALTER TABLE clips ADD COLUMN trigger_reason TEXT", []);
        let _ = self
            .conn
            .execute("ALTER TABLE clips ADD COLUMN bookmarks_json TEXT", []);
        let _ = self.conn.execute(
            "ALTER TABLE clips ADD COLUMN edited INTEGER NOT NULL DEFAULT 0",
            [],
        );
        Ok(())
    }

    pub fn upsert(&self, clip: &ClipEntry) -> Result<(), String> {
        let bookmarks_json = if clip.bookmarks.is_empty() {
            None
        } else {
            serde_json::to_string(&clip.bookmarks).ok()
        };
        self.conn
            .execute(
                "INSERT INTO clips (
                    id, file_path, thumbnail_path, title, source_app,
                    duration_ms, file_size_bytes, width, height, fps,
                    audio_tracks, has_separate_mic_track, parent_clip_id, trigger_reason, bookmarks_json, edited, created_at
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)
                ON CONFLICT(file_path) DO UPDATE SET
                    thumbnail_path = excluded.thumbnail_path,
                    title = excluded.title,
                    duration_ms = excluded.duration_ms,
                    file_size_bytes = excluded.file_size_bytes,
                    width = excluded.width,
                    height = excluded.height,
                    fps = excluded.fps,
                    audio_tracks = excluded.audio_tracks,
                    has_separate_mic_track = excluded.has_separate_mic_track,
                    trigger_reason = COALESCE(excluded.trigger_reason, clips.trigger_reason),
                    bookmarks_json = COALESCE(excluded.bookmarks_json, clips.bookmarks_json),
                    edited = MAX(excluded.edited, clips.edited)",
                params![
                    clip.id,
                    clip.file_path,
                    clip.thumbnail_path,
                    clip.title,
                    clip.source_app,
                    clip.duration_ms as i64,
                    clip.file_size_bytes as i64,
                    clip.width as i64,
                    clip.height as i64,
                    clip.fps as f64,
                    clip.audio_tracks as i64,
                    if clip.has_separate_mic_track { 1 } else { 0 },
                    clip.parent_clip_id,
                    clip.trigger_reason,
                    bookmarks_json,
                    if clip.edited { 1 } else { 0 },
                    clip.created_at,
                ],
            )
            .map_err(|e| format!("SQLite insert error: {e}"))?;
        Ok(())
    }

    pub fn get_by_id(&self, id: &str) -> Result<Option<ClipEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumbnail_path, title, source_app,
                        duration_ms, file_size_bytes, width, height, fps,
                        audio_tracks, has_separate_mic_track, parent_clip_id, trigger_reason, bookmarks_json, edited, created_at
                 FROM clips WHERE id = ?1",
            )
            .map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query_map(params![id], row_to_clip)
            .map_err(|e| e.to_string())?;
        if let Some(row) = rows.next() {
            Ok(Some(row.map_err(|e| e.to_string())?))
        } else {
            Ok(None)
        }
    }

    pub fn list_all(&self) -> Result<Vec<ClipEntry>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, thumbnail_path, title, source_app,
                        duration_ms, file_size_bytes, width, height, fps,
                        audio_tracks, has_separate_mic_track, parent_clip_id, trigger_reason, bookmarks_json, edited, created_at
                 FROM clips ORDER BY created_at DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], row_to_clip)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for r in rows {
            if let Ok(clip) = r {
                if Path::new(&clip.file_path).exists() {
                    out.push(clip);
                } else {
                    let _ = self.delete_by_id(&clip.id);
                }
            }
        }
        Ok(out)
    }

    pub fn rename(&self, id: &str, new_title: &str, new_path: &str) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE clips SET title = ?1, file_path = ?2 WHERE id = ?3",
                params![new_title, new_path, id],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn delete_by_id(&self, id: &str) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM clips WHERE id = ?1", params![id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn set_game_icon(&self, game_name: &str, icon_path: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO game_icons (game_name, icon_path) VALUES (?1, ?2)
                 ON CONFLICT(game_name) DO UPDATE SET icon_path = excluded.icon_path",
                params![game_name, icon_path],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn get_game_icon(&self, game_name: &str) -> Option<String> {
        let p: String = self
            .conn
            .query_row(
                "SELECT icon_path FROM game_icons WHERE game_name = ?1",
                params![game_name],
                |r| r.get(0),
            )
            .ok()?;
        if Path::new(&p).exists() {
            Some(p)
        } else {
            None
        }
    }

    pub fn get_all_game_icons(&self) -> std::collections::HashMap<String, String> {
        let mut map = std::collections::HashMap::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT game_name, icon_path FROM game_icons")
        else {
            return map;
        };
        let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
        else {
            return map;
        };
        for row in rows.flatten() {
            if Path::new(&row.1).exists() {
                map.insert(row.0, row.1);
            }
        }
        map
    }

    pub fn distinct_games(&self) -> Vec<String> {
        let mut out = Vec::new();
        let Ok(mut stmt) = self
            .conn
            .prepare("SELECT DISTINCT source_app FROM clips WHERE source_app IS NOT NULL AND source_app != ''")
        else {
            return out;
        };
        if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
            for r in rows.flatten() {
                out.push(r);
            }
        }
        out
    }

    pub fn scan_folder(&self, folder: &str) -> Result<usize, String> {
        let root = Path::new(folder);
        if !root.exists() {
            return Ok(0);
        }
        let mut added = 0usize;
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let entries = match fs::read_dir(&dir) {
                Ok(e) => e,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase());
                if !matches!(ext.as_deref(), Some("mp4" | "mkv" | "mov" | "webm")) {
                    continue;
                }
                let path_str = p.to_string_lossy().to_string();
                let exists: i64 = self
                    .conn
                    .query_row(
                        "SELECT COUNT(1) FROM clips WHERE file_path = ?1",
                        params![&path_str],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                let inferred_game = p
                    .parent()
                    .filter(|parent| *parent != root)
                    .and_then(|parent| parent.file_name())
                    .and_then(|name| name.to_str())
                    .map(settings::clean_game_name);

                if exists > 0 {
                    if let Some(ref game) = inferred_game {
                        let _ = self.conn.execute(
                            "UPDATE clips SET source_app = ?1 WHERE file_path = ?2 AND (source_app IS NULL OR source_app LIKE '%64-bit%' OR source_app LIKE '%_%')",
                            params![game, &path_str],
                        );
                    }
                    continue;
                }
                if let Ok(clip) = build_clip_entry(&p, inferred_game, None, None) {
                    if self.upsert(&clip).is_ok() {
                        added += 1;
                    }
                }
            }
        }
        Ok(added)
    }
}

pub fn build_clip_entry(
    file_path: &Path,
    source_app: Option<String>,
    parent_clip_id: Option<String>,
    trigger_reason: Option<String>,
) -> Result<ClipEntry, String> {
    build_clip_entry_with_bookmarks(file_path, source_app, parent_clip_id, trigger_reason, Vec::new())
}

pub fn build_clip_entry_with_bookmarks(
    file_path: &Path,
    source_app: Option<String>,
    parent_clip_id: Option<String>,
    trigger_reason: Option<String>,
    bookmarks: Vec<f64>,
) -> Result<ClipEntry, String> {
    let meta = fs::metadata(file_path).map_err(|e| format!("Stat clip failed: {e}"))?;
    let id = Uuid::new_v4().to_string();
    let title = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Clip")
        .to_string();

    let created_at = meta
        .created()
        .or_else(|_| meta.modified())
        .ok()
        .map(|st| {
            let dt: DateTime<Local> = st.into();
            dt.to_rfc3339()
        })
        .unwrap_or_else(|| Local::now().to_rfc3339());

    let probe = ffmpeg::probe_media(file_path).unwrap_or_default();
    let thumb_path = ffmpeg::generate_thumbnail(file_path, &id).ok();

    Ok(ClipEntry {
        id,
        file_path: file_path.to_string_lossy().to_string(),
        thumbnail_path: thumb_path,
        title,
        source_app,
        duration_ms: probe.duration_ms,
        file_size_bytes: meta.len(),
        width: probe.width,
        height: probe.height,
        fps: probe.fps,
        audio_tracks: probe.audio_tracks,
        has_separate_mic_track: probe.audio_tracks >= 2,
        parent_clip_id: parent_clip_id.clone(),
        trigger_reason,
        edited: parent_clip_id.is_some(),
        bookmarks,
        created_at,
    })
}

fn row_to_clip(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipEntry> {
    let bookmarks_raw: Option<String> = row.get(14)?;
    let bookmarks: Vec<f64> = bookmarks_raw
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_default();
    let parent_clip_id: Option<String> = row.get(12)?;
    let edited_col: i64 = row.get(15).unwrap_or(0);

    Ok(ClipEntry {
        id: row.get(0)?,
        file_path: row.get(1)?,
        thumbnail_path: row.get(2)?,
        title: row.get(3)?,
        source_app: row.get(4)?,
        duration_ms: row.get::<_, i64>(5)? as u64,
        file_size_bytes: row.get::<_, i64>(6)? as u64,
        width: row.get::<_, i64>(7)? as u32,
        height: row.get::<_, i64>(8)? as u32,
        fps: row.get::<_, f64>(9)? as f32,
        audio_tracks: row.get::<_, i64>(10)? as u32,
        has_separate_mic_track: row.get::<_, i64>(11)? != 0,
        edited: edited_col != 0 || parent_clip_id.is_some(),
        parent_clip_id,
        trigger_reason: row.get(13)?,
        bookmarks,
        created_at: row.get(16)?,
    })
}

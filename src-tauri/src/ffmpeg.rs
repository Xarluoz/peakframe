use crate::models::{
    AudioLayerEdit, AudioMuteSegment, AudioTrackInfo, ClipWaveform, EncoderInfo, SaveBehavior,
    TrimMode, TrimRequest,
};
use crate::settings;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
pub const CREATE_NO_WINDOW: u32 = 0x08000000;

/// Resolves `ffmpeg` / `ffprobe` from PeakFrame's local bin directory first, falling back to PATH.
pub fn resolve_binary(program: &str) -> String {
    if program.eq_ignore_ascii_case("ffmpeg") || program.eq_ignore_ascii_case("ffprobe") {
        let local = settings::ffmpeg_bin_dir().join(format!("{}.exe", program.to_ascii_lowercase()));
        if local.exists() {
            return local.to_string_lossy().to_string();
        }
    }
    program.to_string()
}

pub fn cmd_hidden(program: &str) -> Command {
    let resolved = resolve_binary(program);
    let mut cmd = Command::new(resolved);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegDownloadProgress {
    pub stage: String, // "downloading" | "extracting" | "verifying"
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
}

const FFMPEG_URLS: &[(&str, u64)] = &[
    (
        "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
        92_000_000,
    ),
    (
        "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip",
        135_000_000,
    ),
];

/// Downloads and installs standalone `ffmpeg.exe` & `ffprobe.exe` into PeakFrame's local bin folder.
pub fn install_ffmpeg_with_progress(app: &AppHandle) -> Result<String, String> {
    let bin_dir = settings::ffmpeg_bin_dir();
    let zip_path = bin_dir.join("ffmpeg-download.zip.part");
    let extract_dir = bin_dir.join("extract_tmp");
    let _ = std::fs::remove_file(&zip_path);
    let _ = std::fs::remove_dir_all(&extract_dir);

    let mut last_err = String::from("Download failed");
    let mut downloaded_ok = false;

    for &(url, approx_bytes) in FFMPEG_URLS {
        let _ = std::fs::remove_file(&zip_path);
        let _ = app.emit(
            "ffmpeg:download-progress",
            FfmpegDownloadProgress {
                stage: "downloading".to_string(),
                downloaded_bytes: 0,
                total_bytes: approx_bytes,
                percent: 0,
            },
        );

        let mut child = match cmd_hidden("curl.exe")
            .args([
                "-fsSL",
                "--retry",
                "2",
                "--connect-timeout",
                "20",
                "--max-time",
                "600",
                "-o",
            ])
            .arg(&zip_path)
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                last_err = format!("Failed to start curl.exe: {e}");
                continue;
            }
        };

        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    if status.success() && zip_path.exists() {
                        let size = std::fs::metadata(&zip_path).map(|m| m.len()).unwrap_or(0);
                        if size > 15_000_000 {
                            downloaded_ok = true;
                        } else {
                            last_err = "Downloaded FFmpeg archive looks incomplete.".to_string();
                        }
                    } else {
                        let mut err_buf = String::new();
                        if let Some(mut se) = child.stderr.take() {
                            use std::io::Read;
                            let _ = se.read_to_string(&mut err_buf);
                        }
                        last_err = if err_buf.trim().is_empty() {
                            format!("Download failed ({status})")
                        } else {
                            err_buf.trim().to_string()
                        };
                    }
                    break;
                }
                Ok(None) => {
                    let cur = std::fs::metadata(&zip_path).map(|m| m.len()).unwrap_or(0);
                    let pct = ((cur as f64 / approx_bytes.max(1) as f64) * 90.0).clamp(0.0, 90.0)
                        as u8;
                    let _ = app.emit(
                        "ffmpeg:download-progress",
                        FfmpegDownloadProgress {
                            stage: "downloading".to_string(),
                            downloaded_bytes: cur,
                            total_bytes: approx_bytes.max(cur),
                            percent: pct,
                        },
                    );
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                Err(e) => {
                    last_err = format!("FFmpeg download error: {e}");
                    break;
                }
            }
        }

        if downloaded_ok {
            break;
        }
    }

    if !downloaded_ok {
        let _ = std::fs::remove_file(&zip_path);
        return Err(last_err);
    }

    let _ = app.emit(
        "ffmpeg:download-progress",
        FfmpegDownloadProgress {
            stage: "extracting".to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 93,
        },
    );

    let _ = std::fs::create_dir_all(&extract_dir);
    let ps_script = format!(
        "$ErrorActionPreference = 'Stop'; \
         Add-Type -AssemblyName System.IO.Compression.FileSystem; \
         $zip = [System.IO.Compression.ZipFile]::OpenRead('{}'); \
         foreach ($entry in $zip.Entries) {{ \
           if ($entry.Name -eq 'ffmpeg.exe' -or $entry.Name -eq 'ffprobe.exe') {{ \
             $dst = Join-Path '{}' $entry.Name; \
             [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dst, $true); \
           }} \
         }}; \
         $zip.Dispose()",
        zip_path.to_string_lossy().replace('\'', "''"),
        bin_dir.to_string_lossy().replace('\'', "''"),
    );

    let ex = cmd_hidden("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
        .output()
        .map_err(|e| format!("Failed to extract FFmpeg archive: {e}"))?;

    let _ = std::fs::remove_file(&zip_path);
    let _ = std::fs::remove_dir_all(&extract_dir);

    if !ex.status.success() {
        let err = String::from_utf8_lossy(&ex.stderr);
        return Err(format!("Failed to extract FFmpeg: {}", err.trim()));
    }

    let _ = app.emit(
        "ffmpeg:download-progress",
        FfmpegDownloadProgress {
            stage: "verifying".to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 98,
        },
    );

    let (ok, ver) = ffmpeg_version();
    if !ok {
        return Err("FFmpeg was extracted but failed to run.".to_string());
    }
    Ok(ver)
}

#[derive(Debug, Default, Clone)]
pub struct MediaProbe {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub audio_tracks: u32,
}

pub fn ffmpeg_version() -> (bool, String) {
    match cmd_hidden("ffmpeg").arg("-version").output() {
        Ok(out) if out.status.success() => {
            let line = String::from_utf8_lossy(&out.stdout)
                .lines()
                .next()
                .unwrap_or("ffmpeg")
                .to_string();
            (true, line)
        }
        _ => (false, "Not found".to_string()),
    }
}

pub fn ffprobe_available() -> bool {
    cmd_hidden("ffprobe")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn ddagrab_available() -> bool {
    cmd_hidden("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).contains("ddagrab"))
        .unwrap_or(false)
}

fn test_encoder(codec: &str) -> bool {
    let status = cmd_hidden("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=256x256:r=30:d=0.1",
            "-frames:v",
            "1",
            "-c:v",
            codec,
            "-f",
            "null",
            "-",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    status.map(|s| s.success()).unwrap_or(false)
}

/// Probes all hardware/software H.264 encoders in parallel for fast startup.
pub fn detect_encoders() -> Vec<EncoderInfo> {
    let candidates = [
        ("h264_nvenc", "NVIDIA NVENC (H.264)", true),
        ("h264_amf", "AMD AMF (H.264)", true),
        ("h264_qsv", "Intel QuickSync (H.264)", true),
        ("libx264", "CPU x264 (Software)", false),
    ];

    std::thread::scope(|s| {
        let handles: Vec<_> = candidates
            .iter()
            .map(|&(id, label, hw)| {
                s.spawn(move || EncoderInfo {
                    id: id.to_string(),
                    label: label.to_string(),
                    available: test_encoder(id),
                    hardware: hw,
                })
            })
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok())
            .collect()
    })
}

pub fn resolve_encoder(preferred: &str, detected: &[EncoderInfo]) -> String {
    if preferred != "auto" {
        if detected
            .iter()
            .any(|e| e.id == preferred && e.available)
        {
            return preferred.to_string();
        }
    }
    for pref in ["h264_nvenc", "h264_amf", "h264_qsv", "libx264"] {
        if detected.iter().any(|e| e.id == pref && e.available) {
            return pref.to_string();
        }
    }
    "libx264".to_string()
}

pub fn encoder_args(codec: &str, bitrate_mbps: u32, fps: u32, hw_zero_copy: bool) -> Vec<String> {
    encoder_args_kbps(codec, bitrate_mbps.max(1) * 1000, fps, hw_zero_copy)
}

pub fn encoder_args_kbps(
    codec: &str,
    bitrate_kbps: u32,
    fps: u32,
    hw_zero_copy: bool,
) -> Vec<String> {
    encoder_args_kbps_inner(codec, bitrate_kbps, fps, hw_zero_copy, false)
}

pub fn encoder_args_target_kbps(codec: &str, bitrate_kbps: u32, fps: u32) -> Vec<String> {
    encoder_args_kbps_inner(codec, bitrate_kbps, fps, false, true)
}

fn encoder_args_kbps_inner(
    codec: &str,
    bitrate_kbps: u32,
    fps: u32,
    hw_zero_copy: bool,
    strict_size: bool,
) -> Vec<String> {
    let br_k = bitrate_kbps.clamp(64, 120_000);
    let br = format!("{br_k}k");
    let maxrate_k = if strict_size {
        ((br_k as f64) * 1.15).round().max((br_k + 32) as f64) as u32
    } else {
        br_k + (br_k / 3).max(400)
    };
    let bufsize_k = if strict_size {
        ((br_k as f64) * 1.5).round().max((br_k + 64) as f64) as u32
    } else {
        br_k * 2
    };
    let maxrate = format!("{maxrate_k}k");
    let bufsize = format!("{bufsize_k}k");
    let gop = fps.max(15).to_string();

    let color_flags = vec![
        "-colorspace".into(),
        "bt709".into(),
        "-color_primaries".into(),
        "bt709".into(),
        "-color_trc".into(),
        "bt709".into(),
    ];

    let mut args = match codec {
        "h264_nvenc" => {
            let mut v = vec![
                "-c:v".into(),
                "h264_nvenc".into(),
                "-preset".into(),
                "p4".into(),
                "-tune".into(),
                "hq".into(),
                "-rc".into(),
                "vbr".into(),
                "-b:v".into(),
                br,
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-spatial-aq".into(),
                "1".into(),
                "-bf".into(),
                "0".into(),
                "-forced-idr".into(),
                "1".into(),
                "-g".into(),
                gop,
            ];
            if !hw_zero_copy {
                v.push("-pix_fmt".into());
                v.push("yuv420p".into());
            }
            v
        }
        "h264_amf" => {
            let mut v = vec![
                "-c:v".into(),
                "h264_amf".into(),
                "-usage".into(),
                "transcoding".into(),
                "-quality".into(),
                "balanced".into(),
                "-rc".into(),
                "vbr_peak".into(),
                "-b:v".into(),
                br,
                "-maxrate".into(),
                maxrate,
                "-bufsize".into(),
                bufsize,
                "-bf".into(),
                "0".into(),
                "-g".into(),
                gop,
            ];
            if !hw_zero_copy {
                v.push("-pix_fmt".into());
                v.push("yuv420p".into());
            }
            v
        }
        "h264_qsv" => vec![
            "-c:v".into(),
            "h264_qsv".into(),
            "-preset".into(),
            "veryfast".into(),
            "-b:v".into(),
            br,
            "-maxrate".into(),
            maxrate,
            "-bufsize".into(),
            bufsize,
            "-bf".into(),
            "0".into(),
            "-g".into(),
            gop,
            "-pix_fmt".into(),
            "yuv420p".into(),
        ],
        _ => vec![
            "-c:v".into(),
            "libx264".into(),
            "-preset".into(),
            "veryfast".into(),
            "-b:v".into(),
            br,
            "-maxrate".into(),
            maxrate,
            "-bufsize".into(),
            bufsize,
            "-bf".into(),
            "0".into(),
            "-g".into(),
            gop,
            "-pix_fmt".into(),
            "yuv420p".into(),
        ],
    };
    args.extend(color_flags);
    args
}

pub fn probe_media(path: &Path) -> Result<MediaProbe, String> {
    let out = cmd_hidden("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("ffprobe failed: {e}"))?;

    if !out.status.success() {
        return Err("ffprobe exited with error".to_string());
    }

    let val: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("ffprobe json error: {e}"))?;

    let mut info = MediaProbe::default();
    if let Some(dur_str) = val
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|d| d.as_str())
    {
        if let Ok(sec) = dur_str.parse::<f64>() {
            info.duration_ms = (sec * 1000.0).round() as u64;
        }
    }

    if let Some(streams) = val.get("streams").and_then(|s| s.as_array()) {
        for s in streams {
            let kind = s.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
            if kind == "video" && info.width == 0 {
                info.width = s.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                info.height = s.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                if let Some(rate) = s.get("avg_frame_rate").and_then(|v| v.as_str()) {
                    info.fps = parse_ratio(rate);
                }
            } else if kind == "audio" {
                info.audio_tracks += 1;
            }
        }
    }
    Ok(info)
}

fn parse_ratio(s: &str) -> f32 {
    if let Some((a, b)) = s.split_once('/') {
        let num = a.parse::<f32>().unwrap_or(0.0);
        let den = b.parse::<f32>().unwrap_or(1.0);
        if den > 0.0 {
            return (num / den * 100.0).round() / 100.0;
        }
    }
    s.parse::<f32>().unwrap_or(0.0)
}

pub fn generate_thumbnail(video_path: &Path, clip_id: &str) -> Result<String, String> {
    let out_path = settings::thumbnails_dir().join(format!("{clip_id}.jpg"));
    let status = cmd_hidden("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-ss",
            "0.5",
            "-i",
        ])
        .arg(video_path)
        .args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "4"])
        .arg(&out_path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("Thumbnail ffmpeg failed: {e}"))?;

    if !status.success() || !out_path.exists() {
        let retry = cmd_hidden("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(video_path)
            .args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "4"])
            .arg(&out_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("Thumbnail retry failed: {e}"))?;
        if !retry.success() {
            return Err("Thumbnail generation failed".to_string());
        }
    }
    Ok(out_path.to_string_lossy().to_string())
}

/// Probes all audio streams inside a clip and returns their 0-based audio track index, label, and kind.
pub fn probe_audio_tracks(video_path: &Path) -> Vec<AudioTrackInfo> {
    let out = cmd_hidden("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a",
            "-show_entries",
            "stream=index:stream_tags=title,handler_name",
            "-of",
            "json",
        ])
        .arg(video_path)
        .output();

    let Ok(out) = out else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }

    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&out.stdout) else {
        return Vec::new();
    };
    let Some(streams) = json.get("streams").and_then(|s| s.as_array()) else {
        return Vec::new();
    };
    let count = streams.len();
    let mut result = Vec::with_capacity(count);

    for (audio_idx, stream) in streams.iter().enumerate() {
        let tags = stream.get("tags");
        let raw_title = tags
            .and_then(|t| t.get("title").and_then(|v| v.as_str()))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let raw_handler = tags
            .and_then(|t| t.get("handler_name").and_then(|v| v.as_str()))
            .map(str::trim)
            .filter(|s| {
                !s.is_empty()
                    && !s.eq_ignore_ascii_case("SoundHandler")
                    && !s.eq_ignore_ascii_case("Core Media Audio")
            });

        let label = raw_title
            .or(raw_handler)
            .map(|s| s.to_string())
            .unwrap_or_else(|| match (count, audio_idx) {
                (1, 0) => "Audio".to_string(),
                (2, 0) => "Game Audio".to_string(),
                (2, 1) => "Microphone".to_string(),
                (3, 0) => "Mixed Audio".to_string(),
                (3, 1) => "Game Audio".to_string(),
                (3, 2) => "Microphone".to_string(),
                (_, 0) => "Mixed Audio".to_string(),
                _ => format!("Track {}", audio_idx + 1),
            });

        let low = label.to_ascii_lowercase();
        let kind = if low.contains("mixed") || (count >= 3 && audio_idx == 0) {
            "mixed"
        } else if low.contains("mic") || low.contains("mikrofon") {
            "mic"
        } else if low.contains("game") || low.contains("system") || low == "audio" {
            "game"
        } else {
            "app"
        };

        result.push(AudioTrackInfo {
            index: audio_idx as u32,
            label,
            kind: kind.to_string(),
        });
    }

    result
}

/// Extracts a single audio track to a lightweight cached `.m4a` for Solo auditioning in the Clip Editor.
pub fn extract_audio_track_preview(
    video_path: &Path,
    clip_id: &str,
    track_index: u32,
) -> Result<String, String> {
    let dir = settings::audio_preview_dir();
    let meta = std::fs::metadata(video_path).map_err(|e| e.to_string())?;
    let sig = meta.len();
    let out_path = dir.join(format!("{clip_id}_{sig}_a{track_index}.m4a"));
    if out_path.exists() {
        return Ok(out_path.to_string_lossy().to_string());
    }
    let tmp = dir.join(format!(".prev_{}.m4a", uuid::Uuid::new_v4()));
    let out = cmd_hidden("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(video_path)
        .args([
            "-map",
            &format!("0:a:{track_index}"),
            "-vn",
            "-c:a",
            "aac",
            "-b:a",
            "128k",
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp)
        .output()
        .map_err(|e| format!("Audio preview extraction failed: {e}"))?;

    if !out.status.success() {
        let _ = std::fs::remove_file(&tmp);
        return Err("Failed to extract audio layer preview.".to_string());
    }
    let _ = std::fs::rename(&tmp, &out_path);
    Ok(out_path.to_string_lossy().to_string())
}

/// Fast audio waveform peak extractor for a specific audio track (~80ms via 4 kHz mono PCM).
pub fn extract_waveform_peaks(
    video_path: &Path,
    track_index: u32,
    buckets: usize,
) -> Result<ClipWaveform, String> {
    let buckets = buckets.clamp(32, 300);
    let out = cmd_hidden("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args([
            "-map",
            &format!("0:a:{track_index}?"),
            "-vn",
            "-ac",
            "1",
            "-ar",
            "4000",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .output()
        .map_err(|e| format!("Waveform extraction failed: {e}"))?;

    if !out.status.success() || out.stdout.len() < 4 {
        return Ok(ClipWaveform {
            peaks: vec![0.1; buckets],
            duration_secs: 0.0,
        });
    }

    let total_samples = out.stdout.len() / 2;
    let duration_secs = total_samples as f64 / 4000.0;
    let mut peaks = vec![0.0f32; buckets];
    let step = (total_samples as f64 / buckets as f64).max(1.0);
    let mut global_max = 0.01f32;

    for b in 0..buckets {
        let start = (b as f64 * step) as usize;
        let end = (((b + 1) as f64 * step) as usize).min(total_samples);
        if start >= end {
            continue;
        }
        let mut sq_sum = 0.0f64;
        let mut peak = 0.0f32;
        for s in start..end {
            let idx = s * 2;
            let sample = i16::from_le_bytes([out.stdout[idx], out.stdout[idx + 1]]) as f32
                / i16::MAX as f32;
            let abs = sample.abs();
            if abs > peak {
                peak = abs;
            }
            sq_sum += (sample as f64) * (sample as f64);
        }
        let rms = (sq_sum / (end - start) as f64).sqrt() as f32;
        let val = rms * 0.65 + peak * 0.35;
        peaks[b] = val;
        if val > global_max {
            global_max = val;
        }
    }

    for p in &mut peaks {
        *p = ((*p / global_max).clamp(0.04, 1.0) * 100.0).round() / 100.0;
    }

    Ok(ClipWaveform {
        peaks,
        duration_secs,
    })
}

fn escape_drawtext(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace(':', "\\:")
        .replace('\'', "\\'")
        .replace('%', "\\%")
}

pub const BYTES_PER_MB: f64 = 1024.0 * 1024.0;
pub const MIN_TARGET_SIZE_MB: f64 = 0.1;
const TARGET_SIZE_SAFETY_FACTOR: f64 = 0.92;
const KBITS_PER_MB: f64 = BYTES_PER_MB * 8.0 / 1000.0; // 8388.608 kbits (1 kbit = 1000 bits for FFmpeg)

/// Formats a target MB value cleanly for filenames (e.g. 10.0 -> "10MB", 8.5 -> "8.5MB").
pub fn format_mb_tag(mb: f64) -> String {
    let s = format!("{:.2}", mb);
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    format!("{trimmed}MB")
}

/// Formats an MB value cleanly for human-readable error/status messages.
pub fn format_mb_display(mb: f64) -> String {
    if mb < 1.0 {
        format!("{:.2} MB", mb)
    } else if (mb - mb.round()).abs() < 0.005 {
        format!("{:.0} MB", mb.round())
    } else if ((mb * 10.0) - (mb * 10.0).round()).abs() < 0.05 {
        format!("{:.1} MB", mb)
    } else {
        format!("{:.2} MB", mb)
    }
}

/// Minimum feasible target size (MB) for a clip of `duration_secs` to stay playable under H.264/AAC.
pub fn min_feasible_target_mb(duration_secs: f64, has_audio: bool) -> f64 {
    let dur = duration_secs.max(1.0);
    let min_total_kbps = if has_audio { 96.0 } else { 64.0 };
    let raw_mb = (min_total_kbps * dur) / (KBITS_PER_MB * TARGET_SIZE_SAFETY_FACTOR);
    let rounded_up = (raw_mb * 10.0).ceil() / 10.0;
    rounded_up.max(MIN_TARGET_SIZE_MB)
}

/// Validates a user-entered target file size (MB) against the source file size and clip duration.
pub fn validate_target_size_mb(
    target_mb: f64,
    original_bytes: u64,
    duration_secs: f64,
    has_audio: bool,
) -> Result<f64, String> {
    if !target_mb.is_finite() || target_mb <= 0.0 {
        return Err("Target file size must be a positive number.".to_string());
    }
    if target_mb < MIN_TARGET_SIZE_MB {
        return Err(format!(
            "Target file size must be at least {:.1} MB.",
            MIN_TARGET_SIZE_MB
        ));
    }
    if original_bytes > 0 {
        let original_mb = original_bytes as f64 / BYTES_PER_MB;
        let target_bytes = (target_mb * BYTES_PER_MB).round() as u64;
        if target_bytes >= original_bytes {
            let mut target_label = format_mb_display(target_mb);
            let mut orig_label = format_mb_display(original_mb);
            if target_label == orig_label {
                target_label = format!("{:.2} MB", target_mb);
                orig_label = format!("{:.2} MB", original_mb);
            }
            return Err(format!(
                "Target size ({target_label}) must be smaller than the original file size ({orig_label})."
            ));
        }
        let min_feasible = min_feasible_target_mb(duration_secs, has_audio);
        if min_feasible < original_mb && target_mb < min_feasible {
            return Err(format!(
                "Target size ({}) is too small for this clip's duration (minimum ~{}).",
                format_mb_display(target_mb),
                format_mb_display(min_feasible),
            ));
        }
    }
    Ok(target_mb)
}

/// Calculates safe target video + audio bitrates (kbps) to fit comfortably under `target_mb`.
pub fn calc_target_bitrates(duration_secs: f64, target_mb: f64, has_audio: bool) -> (u32, u32) {
    let dur = duration_secs.max(1.0);
    // Reserve 8% safety headroom for MP4 container muxing overhead & VBR peaks
    let usable_kbits = target_mb.max(MIN_TARGET_SIZE_MB) * KBITS_PER_MB * TARGET_SIZE_SAFETY_FACTOR;
    let total_kbps = usable_kbits / dur;
    let audio_kbps: u32 = if !has_audio {
        0
    } else if total_kbps >= 4000.0 {
        160
    } else if total_kbps >= 1800.0 {
        128
    } else if total_kbps >= 900.0 {
        96
    } else if total_kbps >= 450.0 {
        64
    } else if total_kbps >= 220.0 {
        48
    } else {
        32
    };
    let video_kbps = (total_kbps - audio_kbps as f64).clamp(64.0, 100_000.0) as u32;
    (video_kbps, audio_kbps)
}

fn push_target_scale_filter(vf_parts: &mut Vec<String>, video_kbps: u32, vertical_crop: bool) {
    if video_kbps < 500 {
        if vertical_crop {
            vf_parts.push("scale=-2:min(ih\\,854)".to_string());
        } else {
            vf_parts.push("scale=-2:min(ih\\,480)".to_string());
        }
    } else if video_kbps < 1800 {
        if vertical_crop {
            vf_parts.push("scale=-2:min(ih\\,1280)".to_string());
        } else {
            vf_parts.push("scale=-2:min(ih\\,720)".to_string());
        }
    }
}

pub fn trim_clip(
    input_path: &Path,
    audio_tracks: u32,
    req: &TrimRequest,
    preferred_encoder: &str,
) -> Result<PathBuf, String> {
    if req.end_secs <= req.start_secs {
        return Err("End time must be greater than start time.".to_string());
    }
    let duration = req.end_secs - req.start_secs;
    let has_audio_output = !req.mute_all_audio && audio_tracks > 0;
    let validated_target_mb = if let Some(target_mb) = req.target_size_mb {
        let original_bytes = std::fs::metadata(input_path).map(|m| m.len()).unwrap_or(0);
        Some(validate_target_size_mb(
            target_mb,
            original_bytes,
            duration,
            has_audio_output,
        )?)
    } else {
        None
    };

    let parent = input_path.parent().unwrap_or_else(|| Path::new("."));
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Clip");

    let has_caption = req
        .caption_text
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let needs_video_reencode = req.mode == TrimMode::AccurateReencode
        || req.vertical_crop
        || has_caption
        || validated_target_mb.is_some();

    let audio_mute_filter = if req.mute_all_audio {
        None
    } else {
        build_audio_mute_filter(&req.muted_audio_segments, req.start_secs, duration)
    };

    let has_layer_edits = !req.audio_layer_edits.is_empty() && !req.mute_all_audio && audio_tracks > 0;
    let probed_tracks = if has_layer_edits {
        probe_audio_tracks(input_path)
    } else {
        Vec::new()
    };

    let final_path = match req.save_behavior {
        SaveBehavior::Overwrite => input_path.to_path_buf(),
        SaveBehavior::NewCopy => {
            let default_suffix = if let Some(mb) = validated_target_mb {
                format!("{stem}_{}", format_mb_tag(mb))
            } else if req.vertical_crop {
                format!("{stem}_9x16")
            } else {
                format!("{stem}_trim")
            };
            let desired_stem = req
                .output_name
                .as_deref()
                .map(settings::sanitize_filename)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_suffix);
            let mut candidate = parent.join(format!("{desired_stem}.mp4"));
            let mut idx = 2;
            while candidate.exists() {
                candidate = parent.join(format!("{desired_stem}_{idx}.mp4"));
                idx += 1;
            }
            candidate
        }
    };

    let temp_out = parent.join(format!(".pgc_trim_{}.mp4", uuid::Uuid::new_v4()));
    let start_str = format!("{:.3}", req.start_secs);
    let dur_str = format!("{:.3}", duration);

    let (initial_video_kbps, initial_audio_kbps) = if let Some(target_mb) = validated_target_mb {
        calc_target_bitrates(duration, target_mb, has_audio_output)
    } else {
        (22_000, 192)
    };

    let mut current_video_kbps = initial_video_kbps;
    let current_audio_kbps = initial_audio_kbps;
    let max_attempts = if validated_target_mb.is_some() { 2 } else { 1 };

    for attempt in 0..max_attempts {
        let mut cmd = cmd_hidden("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);

        if has_layer_edits {
            cmd.args(["-ss", &start_str, "-i"])
                .arg(input_path)
                .args(["-t", &dur_str]);

            let (fc, mapped_outputs, track_labels) = build_per_layer_audio_graph(
                audio_tracks,
                &probed_tracks,
                &req.audio_layer_edits,
                req.mute_mic_track,
                validated_target_mb.is_some(),
                req.start_secs,
                duration,
            );

            let mut vf_parts: Vec<String> = Vec::new();
            if needs_video_reencode {
                if req.vertical_crop {
                    vf_parts.push("crop=trunc(ih*9/32)*2:ih:(iw-trunc(ih*9/32)*2)/2:0".to_string());
                }
                if validated_target_mb.is_some() {
                    push_target_scale_filter(&mut vf_parts, current_video_kbps, req.vertical_crop);
                }
                if let Some(cap) = req.caption_text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let esc = escape_drawtext(cap);
                    let y_expr = match req.caption_position.as_deref().unwrap_or("bottom") {
                        "top" => "h*0.08",
                        "center" => "(h-text_h)/2",
                        _ => "h-text_h-h*0.09",
                    };
                    let font_path = if Path::new(r"C:\Windows\Fonts\segoeuib.ttf").exists() {
                        "C\\:/Windows/Fonts/segoeuib.ttf"
                    } else {
                        "C\\:/Windows/Fonts/arialbd.ttf"
                    };
                    vf_parts.push(format!(
                        "drawtext=fontfile='{font_path}':text='{esc}':fontsize=h*0.048:fontcolor=white:\
                         borderw=3:bordercolor=black@0.85:shadowx=2:shadowy=2:shadowcolor=black@0.65:\
                         x=(w-text_w)/2:y={y_expr}"
                    ));
                }
            }

            let full_fc = if !vf_parts.is_empty() {
                format!("[0:v:0]{}[vout];{fc}", vf_parts.join(","))
            } else {
                fc
            };

            cmd.args(["-filter_complex", &full_fc]);
            if !vf_parts.is_empty() {
                cmd.args(["-map", "[vout]"]);
            } else {
                cmd.args(["-map", "0:v:0"]);
            }
            for label in &mapped_outputs {
                cmd.args(["-map", label]);
            }

            if needs_video_reencode {
                let enc = if validated_target_mb.is_some() {
                    encoder_args_target_kbps(preferred_encoder, current_video_kbps, 60)
                } else {
                    encoder_args_kbps(preferred_encoder, current_video_kbps, 60, false)
                };
                cmd.args(&enc);
            } else {
                cmd.args(["-c:v", "copy", "-avoid_negative_ts", "make_zero"]);
            }

            cmd.args(["-c:a", "aac", "-b:a", &format!("{current_audio_kbps}k")]);
            for (out_idx, name) in track_labels.iter().enumerate() {
                cmd.args([
                    &format!("-metadata:s:a:{out_idx}"),
                    &format!("handler_name={name}"),
                    &format!("-metadata:s:a:{out_idx}"),
                    &format!("title={name}"),
                ]);
            }
            cmd.args(["-movflags", "+faststart"]);
        } else if !needs_video_reencode {
            cmd.args(["-ss", &start_str, "-i"])
                .arg(input_path)
                .args(["-t", &dur_str]);
            if req.mute_all_audio {
                cmd.args(["-map", "0:v:0", "-c:v", "copy", "-an"]);
            } else {
                if req.mute_mic_track && audio_tracks >= 3 {
                    cmd.args(["-map", "0:v:0", "-map", "0:a:1"]);
                } else if req.mute_mic_track && audio_tracks == 2 {
                    cmd.args(["-map", "0:v:0", "-map", "0:a:0"]);
                } else if audio_mute_filter.is_some() {
                    cmd.args(["-map", "0:v:0", "-map", "0:a?"]);
                } else {
                    cmd.args(["-map", "0"]);
                }

                if let Some(ref af) = audio_mute_filter {
                    cmd.args([
                        "-c:v",
                        "copy",
                        "-filter:a",
                        af.as_str(),
                        "-c:a",
                        "aac",
                        "-b:a",
                        "192k",
                    ]);
                } else {
                    cmd.args(["-c", "copy"]);
                }
            }
            cmd.args([
                "-avoid_negative_ts",
                "make_zero",
                "-movflags",
                "+faststart",
            ]);
        } else {
            cmd.args(["-ss", &start_str, "-i"])
                .arg(input_path)
                .args(["-t", &dur_str]);

            // For size-target compression, keep only Track 0 (Mixed) to save audio bitrate!
            if req.mute_all_audio {
                cmd.args(["-map", "0:v:0"]);
            } else if validated_target_mb.is_some() {
                if req.mute_mic_track && audio_tracks >= 3 {
                    cmd.args(["-map", "0:v:0", "-map", "0:a:1?"]);
                } else {
                    cmd.args(["-map", "0:v:0", "-map", "0:a:0?"]);
                }
            } else if req.mute_mic_track && audio_tracks >= 3 {
                cmd.args(["-map", "0:v:0", "-map", "0:a:1"]);
            } else if req.mute_mic_track && audio_tracks == 2 {
                cmd.args(["-map", "0:v:0", "-map", "0:a:0"]);
            } else {
                cmd.args(["-map", "0:v:0", "-map", "0:a?"]);
            }

            // Build video filter chain: 9:16 crop -> auto-scale for tight size targets -> caption drawtext
            let mut vf_parts: Vec<String> = Vec::new();
            if req.vertical_crop {
                vf_parts.push("crop=trunc(ih*9/32)*2:ih:(iw-trunc(ih*9/32)*2)/2:0".to_string());
            }

            if validated_target_mb.is_some() {
                push_target_scale_filter(&mut vf_parts, current_video_kbps, req.vertical_crop);
            }

            if let Some(cap) = req.caption_text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let esc = escape_drawtext(cap);
                let y_expr = match req.caption_position.as_deref().unwrap_or("bottom") {
                    "top" => "h*0.08",
                    "center" => "(h-text_h)/2",
                    _ => "h-text_h-h*0.09",
                };
                let font_path = if Path::new(r"C:\Windows\Fonts\segoeuib.ttf").exists() {
                    "C\\:/Windows/Fonts/segoeuib.ttf"
                } else {
                    "C\\:/Windows/Fonts/arialbd.ttf"
                };
                vf_parts.push(format!(
                    "drawtext=fontfile='{font_path}':text='{esc}':fontsize=h*0.048:fontcolor=white:\
                     borderw=3:bordercolor=black@0.85:shadowx=2:shadowy=2:shadowcolor=black@0.65:\
                     x=(w-text_w)/2:y={y_expr}"
                ));
            }

            if !vf_parts.is_empty() {
                cmd.args(["-vf", &vf_parts.join(",")]);
            }

            let enc = if validated_target_mb.is_some() {
                encoder_args_target_kbps(preferred_encoder, current_video_kbps, 60)
            } else {
                encoder_args_kbps(preferred_encoder, current_video_kbps, 60, false)
            };
            cmd.args(&enc);
            if req.mute_all_audio || audio_tracks == 0 {
                cmd.args(["-an", "-movflags", "+faststart"]);
            } else {
                if let Some(ref af) = audio_mute_filter {
                    cmd.args(["-filter:a", af.as_str()]);
                }
                cmd.args([
                    "-c:a",
                    "aac",
                    "-b:a",
                    &format!("{}k", current_audio_kbps.max(32)),
                    "-movflags",
                    "+faststart",
                ]);
            }
        }

        cmd.arg(&temp_out);
        let out = cmd
            .output()
            .map_err(|e| format!("Failed to run ffmpeg trim: {e}"))?;

        if !out.status.success() {
            let _ = std::fs::remove_file(&temp_out);
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!("Trim failed: {}", stderr.trim()));
        }

        // Closed-loop overshoot guard: if single-pass VBR exceeded the user's target MB,
        // compute exact overshoot ratio and retry once with proportionally tighter video bitrate.
        if let Some(target_mb) = validated_target_mb {
            let target_bytes = (target_mb * BYTES_PER_MB).round() as u64;
            if attempt + 1 < max_attempts {
                if let Ok(meta) = std::fs::metadata(&temp_out) {
                    let actual_bytes = meta.len();
                    if actual_bytes > target_bytes && current_video_kbps > 64 {
                        let audio_bytes = if has_audio_output {
                            (current_audio_kbps as f64) * 1000.0 / 8.0 * duration
                        } else {
                            0.0
                        };
                        let desired_video_bytes =
                            ((target_bytes as f64) * 0.93 - audio_bytes).max((target_bytes as f64) * 0.35);
                        let actual_video_bytes = ((actual_bytes as f64) - audio_bytes).max(1.0);
                        let scale = (desired_video_bytes / actual_video_bytes).clamp(0.35, 0.92);
                        current_video_kbps =
                            ((current_video_kbps as f64) * scale).round().max(64.0) as u32;
                        continue;
                    }
                }
            }
        }
        break;
    }

    if req.save_behavior == SaveBehavior::Overwrite {
        let mut last_err = None;
        for attempt in 0..8 {
            match std::fs::rename(&temp_out, &final_path) {
                Ok(_) => {
                    last_err = None;
                    break;
                }
                Err(e) => {
                    last_err = Some(e);
                    if attempt == 3 {
                        let _ = std::fs::remove_file(&final_path);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(120));
                }
            }
        }
        if let Some(e) = last_err {
            let _ = std::fs::remove_file(&temp_out);
            return Err(format!("Failed to replace original clip: {e}"));
        }
    } else {
        std::fs::rename(&temp_out, &final_path).map_err(|e| {
            let _ = std::fs::remove_file(&temp_out);
            format!("Failed to finalize trimmed clip: {e}")
        })?;
    }

    Ok(final_path)
}

pub fn build_audio_mute_filter(
    segments: &[AudioMuteSegment],
    trim_start: f64,
    trim_duration: f64,
) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for seg in segments {
        let s = (seg.start_secs - trim_start).max(0.0);
        let e = (seg.end_secs - trim_start).min(trim_duration);
        if e > s + 0.02 {
            parts.push(format!("between(t,{s:.3},{e:.3})"));
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(format!("volume=enable='{}':volume=0", parts.join("+")))
    }
}

fn build_single_track_filter_expr(
    muted: bool,
    volume: f32,
    segments: &[AudioMuteSegment],
    trim_start: f64,
    trim_duration: f64,
) -> String {
    if muted || volume <= 0.001 {
        return "volume=0".to_string();
    }
    let mut chain = Vec::new();
    let clamped_vol = volume.clamp(0.0, 2.0);
    if (clamped_vol - 1.0).abs() > 0.01 {
        chain.push(format!("volume={clamped_vol:.3}"));
    }
    if let Some(seg_f) = build_audio_mute_filter(segments, trim_start, trim_duration) {
        chain.push(seg_f);
    }
    if chain.is_empty() {
        "anull".to_string()
    } else {
        chain.join(",")
    }
}

/// Builds a multi-layer FFmpeg filter_complex graph that applies per-layer mute, volume, and cut segments
/// AND recomputes Track 0 (`Mixed Audio`) cleanly from the edited individual layers when `audio_tracks >= 3`.
pub fn build_per_layer_audio_graph(
    audio_tracks: u32,
    probed_tracks: &[AudioTrackInfo],
    edits: &[AudioLayerEdit],
    mute_mic_track: bool,
    mixed_only_output: bool,
    trim_start: f64,
    trim_duration: f64,
) -> (String, Vec<String>, Vec<String>) {
    let edit_map: HashMap<u32, &AudioLayerEdit> =
        edits.iter().map(|e| (e.track_index, e)).collect();

    let label_for = |idx: u32| -> String {
        probed_tracks
            .iter()
            .find(|t| t.index == idx)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| {
                if idx == 0 && audio_tracks >= 3 {
                    "Mixed Audio".to_string()
                } else {
                    format!("Track {}", idx + 1)
                }
            })
    };

    let is_mic_track = |idx: u32| -> bool {
        probed_tracks
            .iter()
            .find(|t| t.index == idx)
            .map(|t| t.kind == "mic")
            .unwrap_or(audio_tracks >= 2 && idx == audio_tracks - 1)
    };

    // Multi-track clip with pre-mixed Track 0 + individual layers 1..audio_tracks
    if audio_tracks >= 3 {
        let global_edit = edit_map.get(&0).copied();
        let mut fc_parts = Vec::new();
        let mut mix_inputs = Vec::new();
        let mut kept_outputs = Vec::new();
        let mut kept_labels = Vec::new();

        for idx in 1..audio_tracks {
            let layer_edit = edit_map.get(&idx).copied();
            let forced_mute = mute_mic_track && is_mic_track(idx);
            let muted = forced_mute
                || layer_edit.map(|e| e.muted).unwrap_or(false)
                || global_edit.map(|e| e.muted).unwrap_or(false);
            let vol = layer_edit.map(|e| e.volume).unwrap_or(1.0)
                * global_edit.map(|e| e.volume).unwrap_or(1.0);

            let mut segs: Vec<AudioMuteSegment> = Vec::new();
            if let Some(le) = layer_edit {
                segs.extend(le.muted_segments.iter().cloned());
            }
            if let Some(ge) = global_edit {
                segs.extend(ge.muted_segments.iter().cloned());
            }

            let expr = build_single_track_filter_expr(muted, vol, &segs, trim_start, trim_duration);
            if mixed_only_output {
                fc_parts.push(format!("[0:a:{idx}]{expr}[m{idx}]"));
                mix_inputs.push(format!("[m{idx}]"));
            } else {
                fc_parts.push(format!("[0:a:{idx}]{expr},asplit=2[m{idx}][k{idx}]"));
                mix_inputs.push(format!("[m{idx}]"));
                kept_outputs.push(format!("[k{idx}]"));
                kept_labels.push(label_for(idx));
            }
        }

        let n = mix_inputs.len();
        if n == 1 {
            fc_parts.push(format!("{}anull[mixed]", mix_inputs[0]));
        } else {
            fc_parts.push(format!(
                "{}amix=inputs={n}:duration=first:normalize=0:dropout_transition=0[mixed]",
                mix_inputs.join("")
            ));
        }

        let mut outputs = vec!["[mixed]".to_string()];
        let mut labels = vec!["Mixed Audio".to_string()];
        if !mixed_only_output {
            outputs.extend(kept_outputs);
            labels.extend(kept_labels);
        }
        return (fc_parts.join(";"), outputs, labels);
    }

    // 1-track or 2-track clip without separate pre-mixed Track 0
    let mut fc_parts = Vec::new();
    let mut outputs = Vec::new();
    let mut labels = Vec::new();
    let max_tracks = if mixed_only_output { 1 } else { audio_tracks };
    for idx in 0..max_tracks {
        if mute_mic_track && audio_tracks == 2 && idx == 1 {
            continue;
        }
        let le = edit_map.get(&idx).copied();
        let muted = le.map(|e| e.muted).unwrap_or(false);
        let vol = le.map(|e| e.volume).unwrap_or(1.0);
        let segs = le.map(|e| e.muted_segments.as_slice()).unwrap_or(&[]);
        let expr = build_single_track_filter_expr(muted, vol, segs, trim_start, trim_duration);
        fc_parts.push(format!("[0:a:{idx}]{expr}[aout{idx}]"));
        outputs.push(format!("[aout{idx}]"));
        labels.push(label_for(idx));
    }
    (fc_parts.join(";"), outputs, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_audio_mute_filter_relative_to_trim() {
        let segs = vec![
            crate::models::AudioMuteSegment {
                start_secs: 1.0,
                end_secs: 2.0, // completely before trim_start (5.0)
            },
            crate::models::AudioMuteSegment {
                start_secs: 4.5,
                end_secs: 7.25, // overlaps start -> 0.000..2.250
            },
            crate::models::AudioMuteSegment {
                start_secs: 12.0,
                end_secs: 16.0, // clipped to trim_duration (10.0) -> 7.000..10.000
            },
        ];
        let af = build_audio_mute_filter(&segs, 5.0, 10.0).unwrap();
        assert_eq!(
            af,
            "volume=enable='between(t,0.000,2.250)+between(t,7.000,10.000)':volume=0"
        );
    }

    #[test]
    fn target_size_bitrate_calculation_fits_budget() {
        let (vk10, ak10) = calc_target_bitrates(30.0, 10.0, true);
        // 30s at 10MB budget -> ~2572 kbps total -> ~2444 kbps video + 128 kbps audio
        assert_eq!(ak10, 128);
        assert!(vk10 > 2200 && vk10 < 2600);

        let (vk25, ak25) = calc_target_bitrates(30.0, 25.0, true);
        assert_eq!(ak25, 160);
        assert!(vk25 > 6000 && vk25 < 6500);

        // Fractional small target scales audio down cleanly
        let (vk_small, ak_small) = calc_target_bitrates(30.0, 1.5, true);
        assert_eq!(ak_small, 48);
        assert!(vk_small >= 300 && vk_small < 400);

        // Muted audio allocates 100% of bitrate budget to video
        let (vk_muted, ak_muted) = calc_target_bitrates(30.0, 10.0, false);
        assert_eq!(ak_muted, 0);
        assert!(vk_muted > vk10);
    }

    #[test]
    fn validate_target_size_enforces_original_and_bounds() {
        let orig_20mb = (20.0 * BYTES_PER_MB) as u64;
        assert!(validate_target_size_mb(12.5, orig_20mb, 30.0, true).is_ok());
        assert!(validate_target_size_mb(19.9, orig_20mb, 30.0, true).is_ok());
        assert!(validate_target_size_mb(20.0, orig_20mb, 30.0, true).is_err());
        assert!(validate_target_size_mb(25.0, orig_20mb, 30.0, true).is_err());
        assert!(validate_target_size_mb(0.0, orig_20mb, 30.0, true).is_err());
        assert!(validate_target_size_mb(-5.0, orig_20mb, 30.0, true).is_err());
        assert!(validate_target_size_mb(0.05, orig_20mb, 30.0, true).is_err());
        assert!(validate_target_size_mb(f64::NAN, orig_20mb, 30.0, true).is_err());
        // 10 minute clip cannot realistically compress into 1 MB
        assert!(validate_target_size_mb(1.0, (200.0 * BYTES_PER_MB) as u64, 600.0, true).is_err());
        // Large clip compressed to > 100 MB (no longer capped at 100 MB)
        assert!(validate_target_size_mb(150.0, (300.0 * BYTES_PER_MB) as u64, 120.0, true).is_ok());
    }

    #[test]
    fn formats_mb_tags_cleanly() {
        assert_eq!(format_mb_tag(10.0), "10MB");
        assert_eq!(format_mb_tag(8.5), "8.5MB");
        assert_eq!(format_mb_tag(12.25), "12.25MB");
    }

    #[test]
    fn builds_per_layer_audio_graph_recomputing_mixed_track() {
        let tracks = vec![
            AudioTrackInfo { index: 0, label: "Mixed Audio".into(), kind: "mixed".into() },
            AudioTrackInfo { index: 1, label: "Rocket League".into(), kind: "app".into() },
            AudioTrackInfo { index: 2, label: "Discord".into(), kind: "app".into() },
            AudioTrackInfo { index: 3, label: "Microphone".into(), kind: "mic".into() },
        ];
        let edits = vec![
            AudioLayerEdit {
                track_index: 2,
                muted: false,
                volume: 0.5,
                muted_segments: vec![],
            },
            AudioLayerEdit {
                track_index: 3,
                muted: false,
                volume: 1.0,
                muted_segments: vec![AudioMuteSegment { start_secs: 10.0, end_secs: 13.0 }],
            },
        ];
        let (fc, outs, labels) =
            build_per_layer_audio_graph(4, &tracks, &edits, false, false, 2.0, 20.0);
        assert!(fc.contains("[0:a:1]anull,asplit=2[m1][k1]"));
        assert!(fc.contains("[0:a:2]volume=0.500,asplit=2[m2][k2]"));
        assert!(fc.contains("[0:a:3]volume=enable='between(t,8.000,11.000)':volume=0,asplit=2[m3][k3]"));
        assert!(fc.contains("[m1][m2][m3]amix=inputs=3"));
        assert_eq!(outs, vec!["[mixed]", "[k1]", "[k2]", "[k3]"]);
        assert_eq!(labels, vec!["Mixed Audio", "Rocket League", "Discord", "Microphone"]);
    }

    #[test]
    fn drawtext_escaping_handles_colons_and_quotes() {
        assert_eq!(escape_drawtext("3:10 Let's go 100%"), "3\\:10 Let\\'s go 100\\%");
    }
}

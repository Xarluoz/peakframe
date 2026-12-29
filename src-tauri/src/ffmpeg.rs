use crate::models::{ClipWaveform, EncoderInfo, SaveBehavior, TrimMode, TrimRequest};
use crate::settings;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
pub const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn cmd_hidden(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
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
    let br_k = bitrate_kbps.clamp(250, 120_000);
    let br = format!("{br_k}k");
    let maxrate = format!("{}k", br_k + (br_k / 3).max(400));
    let bufsize = format!("{}k", br_k * 2);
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

/// Fast audio waveform peak extractor for the Trim Editor timeline (~80ms via 4 kHz mono PCM).
pub fn extract_waveform_peaks(video_path: &Path, buckets: usize) -> Result<ClipWaveform, String> {
    let buckets = buckets.clamp(32, 300);
    let out = cmd_hidden("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-i"])
        .arg(video_path)
        .args(["-vn", "-ac", "1", "-ar", "4000", "-f", "s16le", "pipe:1"])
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

/// Calculates safe target video + audio bitrates (kbps) to fit comfortably under `target_mb`.
pub fn calc_target_bitrates(duration_secs: f64, target_mb: u32) -> (u32, u32) {
    let dur = duration_secs.max(1.0);
    let audio_kbps: u32 = if target_mb <= 10 { 96 } else { 128 };
    // Reserve 10% safety headroom for MP4 container & VBR peaks
    let usable_kbits = (target_mb as f64) * 0.90 * 8.0 * 1024.0;
    let total_kbps = usable_kbits / dur;
    let video_kbps = (total_kbps - audio_kbps as f64).clamp(250.0, 20_000.0) as u32;
    (video_kbps, audio_kbps)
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
        || req.target_size_mb.is_some();

    let audio_mute_filter = if req.mute_all_audio {
        None
    } else {
        build_audio_mute_filter(&req.muted_audio_segments, req.start_secs, duration)
    };

    let final_path = match req.save_behavior {
        SaveBehavior::Overwrite => input_path.to_path_buf(),
        SaveBehavior::NewCopy => {
            let default_suffix = if let Some(mb) = req.target_size_mb {
                format!("{stem}_{mb}MB")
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

    let mut cmd = cmd_hidden("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);

    let start_str = format!("{:.3}", req.start_secs);
    let dur_str = format!("{:.3}", duration);

    if !needs_video_reencode {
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

        // For Discord size-target compression, keep only Track 0 (Mixed) to save audio bitrate!
        if req.mute_all_audio {
            cmd.args(["-map", "0:v:0"]);
        } else if req.target_size_mb.is_some() {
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

        let (video_kbps, audio_kbps) = if let Some(target_mb) = req.target_size_mb {
            let (vk, ak) = calc_target_bitrates(duration, target_mb);
            if vk < 2200 {
                if req.vertical_crop {
                    vf_parts.push("scale=-2:min(ih\\,1280)".to_string());
                } else {
                    vf_parts.push("scale=-2:min(ih\\,720)".to_string());
                }
            }
            (vk, ak)
        } else {
            (22_000, 192)
        };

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

        let enc = encoder_args_kbps(preferred_encoder, video_kbps, 60, false);
        cmd.args(&enc);
        if req.mute_all_audio {
            cmd.args(["-an", "-movflags", "+faststart"]);
        } else {
            if let Some(ref af) = audio_mute_filter {
                cmd.args(["-filter:a", af.as_str()]);
            }
            cmd.args([
                "-c:a",
                "aac",
                "-b:a",
                &format!("{audio_kbps}k"),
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
    segments: &[crate::models::AudioMuteSegment],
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
        let (vk10, ak10) = calc_target_bitrates(30.0, 10);
        // 30s at 10MB budget -> ~2457 kbps total -> ~2361 kbps video + 96 kbps audio
        assert_eq!(ak10, 96);
        assert!(vk10 > 2000 && vk10 < 2500);

        let (vk25, ak25) = calc_target_bitrates(30.0, 25);
        assert_eq!(ak25, 128);
        assert!(vk25 > 5500 && vk25 < 6500);
    }

    #[test]
    fn drawtext_escaping_handles_colons_and_quotes() {
        assert_eq!(escape_drawtext("3:10 Let's go 100%"), "3\\:10 Let\\'s go 100\\%");
    }
}

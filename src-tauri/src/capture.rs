use crate::audio::{AudioRamRing, ManualPcmRecorder};
use crate::ffmpeg;
use crate::models::{AppSettings, AudioMode, CaptureStatus, EncoderInfo, MonitorInfo};
use crate::settings;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TS_PACKET_SIZE: usize = 188;
const TS_SYNC_BYTE: u8 = 0x47;
const MIN_RAM_CAP_BYTES: usize = 256 * 1024 * 1024; // 256 MB floor
const MAX_RAM_CAP_BYTES: usize = 1024 * 1024 * 1024; // 1 GB safety cap

#[derive(Clone)]
struct GopChunk {
    started_at: Instant,
    ended_at: Instant,
    data: Vec<u8>,
}

/// In-memory MPEG-TS GOP ring buffer with automatic duration & RAM cap pruning.
struct VideoRamRing {
    pat_pkt: Option<[u8; TS_PACKET_SIZE]>,
    pmt_pid: Option<u16>,
    pmt_pkt: Option<[u8; TS_PACKET_SIZE]>,
    completed: VecDeque<GopChunk>,
    current: Option<GopChunk>,
    total_bytes: usize,
    max_duration: Duration,
    max_ram_bytes: usize,
    last_packet_at: Option<Instant>,
}

impl VideoRamRing {
    fn new(duration_seconds: u32, bitrate_mbps: u32) -> Self {
        let keep_secs = duration_seconds.max(5) + 5;
        // Estimate ~2x target bitrate for safe RAM cap, clamped to [256 MB, 1 GB]
        let est_bytes = ((bitrate_mbps as usize) * 125_000) * (keep_secs as usize) * 2;
        let max_ram_bytes = est_bytes.clamp(MIN_RAM_CAP_BYTES, MAX_RAM_CAP_BYTES);
        Self {
            pat_pkt: None,
            pmt_pid: None,
            pmt_pkt: None,
            completed: VecDeque::new(),
            current: None,
            total_bytes: 0,
            max_duration: Duration::from_secs(keep_secs as u64),
            max_ram_bytes,
            last_packet_at: None,
        }
    }

    fn push_ts_packet(&mut self, pkt: &[u8; TS_PACKET_SIZE], now: Instant) {
        if pkt[0] != TS_SYNC_BYTE {
            return;
        }
        self.last_packet_at = Some(now);
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | (pkt[2] as u16);

        // Cache latest PAT (PID 0x0000) and discover PMT PID
        if pid == 0x0000 {
            self.pat_pkt = Some(*pkt);
            if let Some(discovered) = parse_pmt_pid_from_pat(pkt) {
                self.pmt_pid = Some(discovered);
            }
        } else if Some(pid) == self.pmt_pid {
            self.pmt_pkt = Some(*pkt);
        }

        let is_keyframe = is_ts_random_access(pkt) && pid != 0x0000 && Some(pid) != self.pmt_pid;

        if is_keyframe {
            if let Some(mut prev) = self.current.take() {
                if !prev.data.is_empty() {
                    prev.ended_at = now;
                    self.completed.push_back(prev);
                }
            }
            let mut next = GopChunk {
                started_at: now,
                ended_at: now,
                data: Vec::with_capacity(256 * 1024),
            };
            // Prepend PAT/PMT at the start of every GOP so any slice is 100% self-contained!
            if let Some(pat) = self.pat_pkt {
                next.data.extend_from_slice(&pat);
                self.total_bytes += TS_PACKET_SIZE;
            }
            if let Some(pmt) = self.pmt_pkt {
                next.data.extend_from_slice(&pmt);
                self.total_bytes += TS_PACKET_SIZE;
            }
            next.data.extend_from_slice(pkt);
            self.total_bytes += TS_PACKET_SIZE;
            self.current = Some(next);
            self.prune(now);
        } else if let Some(ref mut cur) = self.current {
            cur.data.extend_from_slice(pkt);
            cur.ended_at = now;
            self.total_bytes += TS_PACKET_SIZE;
            if self.total_bytes > self.max_ram_bytes {
                self.prune(now);
            }
        }
    }

    fn prune(&mut self, now: Instant) {
        while let Some(front) = self.completed.front() {
            let too_old = now.saturating_duration_since(front.ended_at) > self.max_duration;
            let over_ram = self.total_bytes > self.max_ram_bytes && self.completed.len() > 2;
            if too_old || over_ram {
                if let Some(removed) = self.completed.pop_front() {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.data.len());
                }
            } else {
                break;
            }
        }
    }

    fn buffered_seconds(&self) -> f64 {
        let first_start = self
            .completed
            .front()
            .or(self.current.as_ref())
            .map(|g| g.started_at);
        let last_end = self.last_packet_at;
        match (first_start, last_end) {
            (Some(s), Some(e)) if e > s => e.duration_since(s).as_secs_f64(),
            _ => 0.0,
        }
    }

    fn gop_count(&self) -> usize {
        self.completed.len() + if self.current.is_some() { 1 } else { 0 }
    }

    fn ram_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Snapshot the last `target_secs` (+ 1 GOP margin) from RAM without copying un-needed GOPs.
    /// Returns `(ts_bytes, exact_start_instant, exact_end_instant)`.
    fn snapshot_last_seconds(&self, target_secs: u32) -> Option<(Vec<u8>, Instant, Instant)> {
        let end = self.last_packet_at?;
        let wanted = Duration::from_secs(target_secs as u64 + 1);
        let cutoff = end.checked_sub(wanted).unwrap_or(end);

        // Gather references to completed GOPs covering [cutoff .. end] plus current in-progress GOP
        let mut selected: Vec<&GopChunk> = Vec::new();
        for gop in &self.completed {
            if gop.ended_at >= cutoff {
                selected.push(gop);
            }
        }
        if let Some(ref cur) = self.current {
            if !cur.data.is_empty() {
                selected.push(cur);
            }
        }
        // If buffer just started and nothing exceeded cutoff, take everything we have
        if selected.is_empty() {
            for gop in &self.completed {
                selected.push(gop);
            }
            if let Some(ref cur) = self.current {
                if !cur.data.is_empty() {
                    selected.push(cur);
                }
            }
        }
        if selected.is_empty() {
            return None;
        }

        let start = selected[0].started_at;
        let total: usize = selected.iter().map(|g| g.data.len()).sum();
        let mut out = Vec::with_capacity(total);
        for g in selected {
            out.extend_from_slice(&g.data);
        }
        Some((out, start, end))
    }
}

fn is_ts_random_access(pkt: &[u8; TS_PACKET_SIZE]) -> bool {
    let afc = (pkt[3] >> 4) & 0x03;
    if (afc == 2 || afc == 3) && pkt[4] > 0 {
        (pkt[5] & 0x40) != 0
    } else {
        false
    }
}

fn parse_pmt_pid_from_pat(pkt: &[u8; TS_PACKET_SIZE]) -> Option<u16> {
    let afc = (pkt[3] >> 4) & 0x03;
    let mut offset = 4usize;
    if afc == 3 {
        let af_len = pkt[4] as usize;
        offset = 5 + af_len;
    } else if afc != 1 {
        return None;
    }
    if offset >= TS_PACKET_SIZE {
        return None;
    }
    // PUSI -> pointer field at payload start
    if (pkt[1] & 0x40) != 0 {
        let ptr = pkt[offset] as usize;
        offset += 1 + ptr;
    }
    // PAT section header is 8 bytes; program entries start at offset + 8 (4 bytes each)
    let mut pos = offset + 8;
    while pos + 4 <= TS_PACKET_SIZE {
        let prog_num = ((pkt[pos] as u16) << 8) | (pkt[pos + 1] as u16);
        let pmt_pid = (((pkt[pos + 2] & 0x1F) as u16) << 8) | (pkt[pos + 3] as u16);
        if prog_num != 0 && pmt_pid != 0 && pmt_pid != 0x1FFF {
            return Some(pmt_pid);
        }
        pos += 4;
    }
    None
}

#[derive(Default, Clone)]
struct CaptureTelemetry {
    live_fps: f32,
    dropped_frames: u64,
    last_stderr_line: Option<String>,
}

pub struct BufferSession {
    process: Child,
    stop_flag: Arc<AtomicBool>,
    video_ring: Arc<Mutex<VideoRamRing>>,
    telemetry: Arc<Mutex<CaptureTelemetry>>,
    stdout_join: Option<std::thread::JoinHandle<()>>,
    stderr_join: Option<std::thread::JoinHandle<()>>,
    encoder: String,
    backend: String,
    duration_seconds: u32,
    audio_mode: AudioMode,
    app_audios: Vec<(String, AudioRamRing)>,
    mic_audio: Option<AudioRamRing>,
    audio_status: String,
}

pub struct ManualSession {
    process: Child,
    temp_video: PathBuf,
    app_audios: Vec<(String, ManualPcmRecorder)>,
    mic_audio: Option<ManualPcmRecorder>,
    audio_mode: AudioMode,
    started_at: Instant,
    game_name: Option<String>,
    bookmarks: Vec<f64>,
}

pub struct CaptureManager {
    buffer: Option<BufferSession>,
    buffer_paused: bool,
    desired_buffer_active: bool,
    manual: Option<ManualSession>,
    pub last_error: Option<String>,
    pub detected_encoders: Vec<EncoderInfo>,
    pub ddagrab_ok: bool,
}

impl CaptureManager {
    pub fn new(detected_encoders: Vec<EncoderInfo>, ddagrab_ok: bool) -> Self {
        Self {
            buffer: None,
            buffer_paused: false,
            desired_buffer_active: false,
            manual: None,
            last_error: None,
            detected_encoders,
            ddagrab_ok,
        }
    }

    pub fn status(&mut self, settings: &AppSettings) -> CaptureStatus {
        let mut crashed = false;
        if let Some(ref mut b) = self.buffer {
            if let Ok(Some(exit)) = b.process.try_wait() {
                let err_detail = b
                    .telemetry
                    .lock()
                    .last_stderr_line
                    .clone()
                    .map(|l| format!(" — {l}"))
                    .unwrap_or_default();
                self.last_error = Some(format!(
                    "Replay buffer stopped unexpectedly ({exit}){err_detail}"
                ));
                crashed = true;
            }
        }
        if crashed {
            self.stop_buffer_internal(false);
        }

        let (
            buffer_running,
            active_encoder,
            capture_backend,
            buffer_segments,
            buffer_seconds,
            buffer_ram_mb,
            live_fps,
            dropped_frames,
            audio_status,
        ) = if let Some(ref b) = self.buffer {
            let (segs, secs, vid_bytes) = {
                let vr = b.video_ring.lock();
                (vr.gop_count(), vr.buffered_seconds(), vr.ram_bytes())
            };
            let audio_bytes: usize = b.app_audios.iter().map(|(_, a)| a.ram_bytes()).sum::<usize>()
                + b.mic_audio.as_ref().map(|m| m.ram_bytes()).unwrap_or(0);
            let total_mb = ((vid_bytes + audio_bytes) as f64 / (1024.0 * 1024.0) * 10.0).round() / 10.0;
            let tel = b.telemetry.lock().clone();
            (
                true,
                b.encoder.clone(),
                b.backend.clone(),
                segs,
                (secs * 10.0).round() / 10.0,
                total_mb,
                tel.live_fps,
                tel.dropped_frames,
                b.audio_status.clone(),
            )
        } else {
            let resolved =
                ffmpeg::resolve_encoder(&settings.capture.encoder, &self.detected_encoders);
            (
                false,
                resolved,
                "idle".to_string(),
                0,
                0.0,
                0.0,
                0.0,
                0,
                "idle".to_string(),
            )
        };

        let (manual_recording, manual_elapsed_secs, manual_bookmarks) = if let Some(ref m) = self.manual {
            (true, m.started_at.elapsed().as_secs(), m.bookmarks.clone())
        } else {
            (false, 0, Vec::new())
        };

        let low_disk_warning = settings::low_disk_warning_for(&settings.storage.destination_folder);

        CaptureStatus {
            buffer_running,
            buffer_paused: self.buffer_paused,
            manual_recording,
            manual_elapsed_secs,
            manual_bookmarks,
            active_encoder,
            capture_backend,
            buffer_segments,
            buffer_duration_secs: settings.capture.duration_seconds,
            buffer_seconds,
            buffer_ram_mb,
            live_fps,
            dropped_frames,
            last_error: self.last_error.clone(),
            low_disk_warning,
            audio_status,
        }
    }

    /// Automatically recovers the replay buffer after Windows sleep/wake, display mode reset, or FFmpeg stall.
    pub fn check_and_recover_buffer(
        &mut self,
        settings: &AppSettings,
        monitors: &[MonitorInfo],
    ) -> bool {
        if !self.desired_buffer_active || self.buffer_paused {
            return false;
        }
        let needs_restart = match self.buffer {
            None => true,
            Some(ref mut b) => {
                if matches!(b.process.try_wait(), Ok(Some(_))) {
                    true
                } else {
                    let stalled = b
                        .video_ring
                        .lock()
                        .last_packet_at
                        .map(|t| t.elapsed() > Duration::from_secs(8))
                        .unwrap_or(false);
                    stalled
                }
            }
        };
        if needs_restart {
            let _ = self.start_buffer(settings, monitors);
            return true;
        }
        false
    }

    pub fn start_buffer(
        &mut self,
        settings: &AppSettings,
        monitors: &[MonitorInfo],
    ) -> Result<(), String> {
        self.stop_buffer_internal(false);
        self.last_error = None;
        self.buffer_paused = false;

        let encoder = ffmpeg::resolve_encoder(&settings.capture.encoder, &self.detected_encoders);
        let duration = settings.capture.duration_seconds.max(5);
        let mon = monitors
            .get(settings.capture.monitor_index)
            .or_else(|| monitors.first());

        // Start completely decoupled RAM audio ring buffers (buffer + 8s safety margin)
        let ring_secs = duration + 8;
        let mut status_parts = Vec::new();
        let mut app_audios: Vec<(String, AudioRamRing)> = Vec::new();

        if settings.capture.audio_mode == AudioMode::PerApp {
            let targets = crate::windows_util::find_pids_for_target_apps(
                &settings.capture.target_apps,
                settings.capture.target_app.as_deref(),
            );
            for (pid, app_name) in targets {
                match AudioRamRing::start_process_loopback(
                    pid,
                    app_name.clone(),
                    ring_secs,
                    settings.capture.system_volume,
                ) {
                    Ok(h) => {
                        status_parts.push(app_name.clone());
                        app_audios.push((app_name, h));
                    }
                    Err(e) => {
                        status_parts.push(format!("{app_name} err ({e})"));
                    }
                }
            }
            if app_audios.is_empty() {
                status_parts.push("Per-App fallback: System".to_string());
                if let Ok(h) = AudioRamRing::start_loopback(
                    settings.capture.output_device.clone(),
                    ring_secs,
                    settings.capture.system_volume,
                ) {
                    app_audios.push(("Game Audio".to_string(), h));
                }
            }
        } else {
            match AudioRamRing::start_loopback(
                settings.capture.output_device.clone(),
                ring_secs,
                settings.capture.system_volume,
            ) {
                Ok(h) => {
                    status_parts.push(format!("System: {}", h.label));
                    app_audios.push(("Game Audio".to_string(), h));
                }
                Err(e) => {
                    status_parts.push(format!("System off ({e})"));
                }
            }
        }

        let want_mic = matches!(
            settings.capture.audio_mode,
            AudioMode::SystemAndMicSeparate | AudioMode::SystemAndMicMixed | AudioMode::PerApp
        ) && !settings.capture.mic_muted;

        let mic_audio = if want_mic {
            match AudioRamRing::start_mic(
                settings.capture.mic_device.clone(),
                ring_secs,
                settings.capture.mic_volume,
            ) {
                Ok(h) => {
                    status_parts.push(format!("Mic: {}", h.label));
                    Some(h)
                }
                Err(e) => {
                    status_parts.push(format!("Mic off ({e})"));
                    None
                }
            }
        } else {
            None
        };

        // Spawn dedicated VIDEO-ONLY FFmpeg writing MPEG-TS to stdout -> Rust RAM GOP ring!
        let (mut process, backend) = match spawn_video_only_capture(
            settings,
            mon,
            &encoder,
            self.ddagrab_ok,
            true,
            None,
        ) {
            Ok(res) => res,
            Err(e) => {
                for (_, a) in app_audios {
                    a.stop();
                }
                if let Some(m) = mic_audio {
                    m.stop();
                }
                return Err(e);
            }
        };

        let stop_flag = Arc::new(AtomicBool::new(false));
        let video_ring = Arc::new(Mutex::new(VideoRamRing::new(
            duration,
            settings.capture.bitrate_mbps,
        )));
        let telemetry = Arc::new(Mutex::new(CaptureTelemetry::default()));

        let stdout_join = process.stdout.take().map(|mut stdout| {
            let ring_c = video_ring.clone();
            let stop_c = stop_flag.clone();
            std::thread::spawn(move || {
                let mut read_buf = vec![0u8; 64 * 1024];
                let mut accum: Vec<u8> = Vec::with_capacity(128 * 1024);
                let mut pkt = [0u8; TS_PACKET_SIZE];

                while !stop_c.load(Ordering::Relaxed) {
                    match stdout.read(&mut read_buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let now = Instant::now();
                            accum.extend_from_slice(&read_buf[..n]);
                            let mut pos = 0usize;
                            let mut guard = ring_c.lock();
                            while pos + TS_PACKET_SIZE <= accum.len() {
                                if accum[pos] != TS_SYNC_BYTE {
                                    pos += 1;
                                    continue;
                                }
                                pkt.copy_from_slice(&accum[pos..pos + TS_PACKET_SIZE]);
                                guard.push_ts_packet(&pkt, now);
                                pos += TS_PACKET_SIZE;
                            }
                            drop(guard);
                            if pos > 0 {
                                accum.drain(..pos);
                            }
                        }
                        Err(_) => break,
                    }
                }
            })
        });

        let stderr_join = process.stderr.take().map(|stderr| {
            let tel_c = telemetry.clone();
            let stop_c = stop_flag.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if stop_c.load(Ordering::Relaxed) {
                        break;
                    }
                    let trimmed = line.trim();
                    if let Some(val) = trimmed.strip_prefix("fps=") {
                        if let Ok(fps) = val.trim().parse::<f32>() {
                            tel_c.lock().live_fps = (fps * 10.0).round() / 10.0;
                        }
                    } else if let Some(val) = trimmed.strip_prefix("drop_frames=") {
                        if let Ok(d) = val.trim().parse::<u64>() {
                            tel_c.lock().dropped_frames = d;
                        }
                    } else if !trimmed.is_empty()
                        && !trimmed.contains('=')
                        && !trimmed.starts_with("progress")
                    {
                        tel_c.lock().last_stderr_line = Some(trimmed.to_string());
                    }
                }
            })
        });

        self.buffer = Some(BufferSession {
            process,
            stop_flag,
            video_ring,
            telemetry,
            stdout_join,
            stderr_join,
            encoder,
            backend,
            duration_seconds: duration,
            audio_mode: settings.capture.audio_mode.clone(),
            app_audios,
            mic_audio,
            audio_status: status_parts.join(" · "),
        });

        self.desired_buffer_active = true;
        Ok(())
    }

    pub fn stop_buffer(&mut self) {
        self.stop_buffer_internal(true);
    }

    fn stop_buffer_internal(&mut self, clear_desired: bool) {
        if clear_desired {
            self.desired_buffer_active = false;
        }
        if let Some(mut b) = self.buffer.take() {
            b.stop_flag.store(true, Ordering::Relaxed);
            graceful_stop_ffmpeg(&mut b.process);
            if let Some(j) = b.stdout_join.take() {
                let _ = j.join();
            }
            if let Some(j) = b.stderr_join.take() {
                let _ = j.join();
            }
            for (_, a) in b.app_audios {
                a.stop();
            }
            if let Some(m) = b.mic_audio {
                m.stop();
            }
        }
        self.buffer_paused = false;
    }

    pub fn toggle_pause(
        &mut self,
        settings: &AppSettings,
        monitors: &[MonitorInfo],
    ) -> Result<bool, String> {
        if self.buffer.is_some() {
            self.stop_buffer();
            self.buffer_paused = true;
            Ok(true)
        } else {
            self.start_buffer(settings, monitors)?;
            self.buffer_paused = false;
            Ok(false)
        }
    }

    pub fn save_replay_clip(
        &mut self,
        settings: &AppSettings,
        game_name: Option<String>,
    ) -> Result<PathBuf, String> {
        let Some(ref b) = self.buffer else {
            return Err("Replay buffer is not running. Start the buffer first.".to_string());
        };

        let Some((ts_bytes, t_start, t_end)) =
            b.video_ring.lock().snapshot_last_seconds(b.duration_seconds)
        else {
            return Err(
                "Buffer is still warming up. Wait a couple of seconds and try again.".to_string(),
            );
        };

        let work_dir = settings::app_data_dir().join("save_tmp");
        let _ = fs::create_dir_all(&work_dir);
        let stamp = uuid::Uuid::new_v4().to_string();
        let temp_ts = work_dir.join(format!("snap_{stamp}.ts"));
        let temp_mic = work_dir.join(format!("snap_{stamp}_mic.pcm"));

        // Write RAM video GOP snapshot to temp .ts
        {
            let file =
                File::create(&temp_ts).map_err(|e| format!("Failed to write temp video: {e}"))?;
            let mut w = BufWriter::with_capacity(512 * 1024, file);
            w.write_all(&ts_bytes)
                .map_err(|e| format!("Failed to flush temp video: {e}"))?;
        }

        // Snapshot exact matching wall-clock [t_start .. t_end] from RAM audio rings!
        let mut app_pcms: Vec<(String, PathBuf)> = Vec::new();
        for (idx, (label, ring)) in b.app_audios.iter().enumerate() {
            let pcm_path = work_dir.join(format!("snap_{stamp}_app_{idx}.pcm"));
            let ok = ring.write_window_pcm(t_start, t_end, &pcm_path).unwrap_or(false);
            if ok && pcm_path.exists() {
                app_pcms.push((label.clone(), pcm_path));
            } else {
                let _ = fs::remove_file(&pcm_path);
            }
        }
        let has_mic = b
            .mic_audio
            .as_ref()
            .and_then(|m| m.write_window_pcm(t_start, t_end, &temp_mic).ok())
            .unwrap_or(false);

        let out_path = settings::format_clip_output_path(settings, game_name.as_deref());
        let res = mux_decoupled_clip(
            &temp_ts,
            &app_pcms,
            if has_mic { Some(temp_mic.as_path()) } else { None },
            &b.audio_mode,
            Some(b.duration_seconds as f64),
            &out_path,
        );

        let _ = fs::remove_file(&temp_ts);
        for (_, p) in &app_pcms {
            let _ = fs::remove_file(p);
        }
        let _ = fs::remove_file(&temp_mic);

        res.map(|_| out_path)
    }

    pub fn start_manual(
        &mut self,
        settings: &AppSettings,
        monitors: &[MonitorInfo],
        game_name: Option<String>,
    ) -> Result<(), String> {
        if self.manual.is_some() {
            return Err("Manual recording is already running.".to_string());
        }
        self.last_error = None;

        let encoder = ffmpeg::resolve_encoder(&settings.capture.encoder, &self.detected_encoders);
        let mon = monitors
            .get(settings.capture.monitor_index)
            .or_else(|| monitors.first());

        let work_dir = settings::app_data_dir().join("manual_tmp");
        let _ = fs::create_dir_all(&work_dir);
        let stamp = uuid::Uuid::new_v4().to_string();
        let temp_video = work_dir.join(format!("rec_{stamp}.ts"));
        let temp_mic = work_dir.join(format!("rec_{stamp}_mic.pcm"));

        let (process, _backend) = spawn_video_only_capture(
            settings,
            mon,
            &encoder,
            self.ddagrab_ok,
            false,
            Some(&temp_video),
        )?;

        let started_at = Instant::now();
        let mut app_audios: Vec<(String, ManualPcmRecorder)> = Vec::new();
        if settings.capture.audio_mode == AudioMode::PerApp {
            let targets = crate::windows_util::find_pids_for_target_apps(
                &settings.capture.target_apps,
                settings.capture.target_app.as_deref(),
            );
            for (idx, (pid, app_name)) in targets.into_iter().enumerate() {
                let pcm_path = work_dir.join(format!("rec_{stamp}_app_{idx}.pcm"));
                if let Ok(rec) = ManualPcmRecorder::start_process_loopback(
                    pid,
                    app_name.clone(),
                    pcm_path,
                    settings.capture.system_volume,
                    started_at,
                ) {
                    app_audios.push((app_name, rec));
                }
            }
            if app_audios.is_empty() {
                let temp_sys = work_dir.join(format!("rec_{stamp}_sys.pcm"));
                if let Ok(rec) = ManualPcmRecorder::start(
                    true,
                    settings.capture.output_device.clone(),
                    temp_sys,
                    settings.capture.system_volume,
                    started_at,
                ) {
                    app_audios.push(("Game Audio".to_string(), rec));
                }
            }
        } else {
            let temp_sys = work_dir.join(format!("rec_{stamp}_sys.pcm"));
            if let Ok(rec) = ManualPcmRecorder::start(
                true,
                settings.capture.output_device.clone(),
                temp_sys,
                settings.capture.system_volume,
                started_at,
            ) {
                app_audios.push(("Game Audio".to_string(), rec));
            }
        }

        let want_mic = matches!(
            settings.capture.audio_mode,
            AudioMode::SystemAndMicSeparate | AudioMode::SystemAndMicMixed | AudioMode::PerApp
        ) && !settings.capture.mic_muted;

        let mic_audio = if want_mic {
            ManualPcmRecorder::start(
                false,
                settings.capture.mic_device.clone(),
                temp_mic,
                settings.capture.mic_volume,
                started_at,
            )
            .ok()
        } else {
            None
        };

        self.manual = Some(ManualSession {
            process,
            temp_video,
            app_audios,
            mic_audio,
            audio_mode: settings.capture.audio_mode.clone(),
            started_at,
            game_name,
            bookmarks: Vec::new(),
        });
        Ok(())
    }

    pub fn add_manual_bookmark(&mut self) -> Result<f64, String> {
        let Some(ref mut m) = self.manual else {
            return Err("Start a manual recording first to drop a highlight bookmark.".to_string());
        };
        let secs = (m.started_at.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        m.bookmarks.push(secs);
        Ok(secs)
    }

    pub fn stop_manual(
        &mut self,
        settings: &AppSettings,
    ) -> Result<(PathBuf, Option<String>, Vec<f64>), String> {
        let Some(mut m) = self.manual.take() else {
            return Err("No manual recording is active.".to_string());
        };

        graceful_stop_ffmpeg(&mut m.process);
        let mut app_paths: Vec<(String, PathBuf)> = Vec::new();
        for (label, rec) in m.app_audios {
            let p = rec.path.clone();
            rec.stop();
            app_paths.push((label, p));
        }
        let mic_path = m.mic_audio.as_ref().map(|a| a.path.clone());
        if let Some(mic) = m.mic_audio {
            mic.stop();
        }

        if !m.temp_video.exists() {
            return Err("Manual recording produced no video file.".to_string());
        }

        let out_path = settings::format_clip_output_path(settings, m.game_name.as_deref());
        let existing_apps: Vec<(String, PathBuf)> = app_paths
            .iter()
            .filter(|(_, p)| p.exists())
            .cloned()
            .collect();
        let mic_ref = mic_path.as_deref().filter(|p| p.exists());

        let res = mux_decoupled_clip(
            &m.temp_video,
            &existing_apps,
            mic_ref,
            &m.audio_mode,
            None,
            &out_path,
        );

        let _ = fs::remove_file(&m.temp_video);
        for (_, p) in app_paths {
            let _ = fs::remove_file(p);
        }
        if let Some(p) = mic_path {
            let _ = fs::remove_file(p);
        }

        res.map(|_| (out_path, m.game_name, m.bookmarks))
    }

    pub fn shutdown(&mut self) {
        self.stop_buffer();
        if let Some(mut m) = self.manual.take() {
            graceful_stop_ffmpeg(&mut m.process);
            for (_, a) in m.app_audios {
                a.stop();
            }
            if let Some(mic) = m.mic_audio {
                mic.stop();
            }
        }
    }

    pub fn is_buffer_running(&self) -> bool {
        self.buffer.is_some()
    }

    /// Returns instantaneous dB level of the active microphone RAM ring (zero allocations).
    pub fn mic_live_rms_db(&self) -> Option<f32> {
        let b = self.buffer.as_ref()?;
        let mic = b.mic_audio.as_ref()?;
        Some(mic.live_rms_db())
    }

    /// Returns `(live_rms_db, latest_16khz_mono_samples)` from the active microphone RAM ring.
    pub fn mic_live_sample(&self, sample_count: usize) -> Option<(f32, Vec<f32>)> {
        let b = self.buffer.as_ref()?;
        let mic = b.mic_audio.as_ref()?;
        Some(mic.live_rms_and_mono_16k(sample_count))
    }

}

fn target_height(res: &str) -> Option<u32> {
    match res {
        "1440p" => Some(1440),
        "1080p" => Some(1080),
        "720p" => Some(720),
        _ => None,
    }
}

/// Spawn a dedicated VIDEO-ONLY FFmpeg process (never blocked by audio pipes).
/// Tries zero-copy GPU D3D11 first for NVENC/AMF at native resolution, automatically falling back
/// to `ddagrab + hwdownload` (for AMD/Intel/QSV/x264 or downscaling) and finally `gdigrab`.
fn spawn_video_only_capture(
    settings: &AppSettings,
    mon: Option<&MonitorInfo>,
    encoder: &str,
    try_ddagrab: bool,
    stream_to_stdout: bool,
    file_output: Option<&Path>,
) -> Result<(Child, String), String> {
    let fps = settings.capture.fps.max(15);
    let mon_idx = mon.map(|m| m.index).unwrap_or(0);
    let mon_h = mon.map(|m| m.height).unwrap_or(1080);
    let requested_h = target_height(&settings.capture.resolution);
    let needs_scale = requested_h.map(|h| h != mon_h).unwrap_or(false);

    let try_spawn = |mode: &str| -> Result<Child, String> {
        let zero_copy = mode == "ddagrab_zc";
        let enc_args = ffmpeg::encoder_args(encoder, settings.capture.bitrate_mbps, fps, zero_copy);
        let mut cmd = ffmpeg::cmd_hidden("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        if stream_to_stdout {
            cmd.args(["-progress", "pipe:2"]);
        }

        match mode {
            "ddagrab_hdr" => {
                let mut spec = format!(
                    "ddagrab=output_idx={mon_idx}:framerate={fps}:draw_mouse=1:dup_fmt=rgba16f,\
                     hwdownload,format=rgba64le,zscale=t=linear:npl=100,format=gbrpf32le,\
                     zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv"
                );
                if needs_scale {
                    if let Some(h) = requested_h {
                        spec.push_str(&format!(",scale=-2:{h}"));
                    }
                }
                spec.push_str(",format=yuv420p");
                cmd.args(["-f", "lavfi", "-i", &spec]);
            }
            "ddagrab_zc" => {
                let spec = format!("ddagrab=output_idx={mon_idx}:framerate={fps}:draw_mouse=1");
                cmd.args(["-f", "lavfi", "-i", &spec]);
            }
            "ddagrab_hw" => {
                let mut spec = format!(
                    "ddagrab=output_idx={mon_idx}:framerate={fps}:draw_mouse=1,hwdownload,format=bgra"
                );
                if needs_scale {
                    if let Some(h) = requested_h {
                        spec.push_str(&format!(",scale=-2:{h}"));
                    }
                }
                spec.push_str(",format=yuv420p");
                cmd.args(["-f", "lavfi", "-i", &spec]);
            }
            _ => {
                cmd.args([
                    "-f",
                    "gdigrab",
                    "-framerate",
                    &fps.to_string(),
                    "-draw_mouse",
                    "1",
                ]);
                if let Some(m) = mon {
                    cmd.args([
                        "-offset_x",
                        &m.x.to_string(),
                        "-offset_y",
                        &m.y.to_string(),
                        "-video_size",
                        &format!("{}x{}", m.width, m.height),
                    ]);
                }
                cmd.args(["-i", "desktop"]);
                if needs_scale {
                    if let Some(h) = requested_h {
                        cmd.args(["-vf", &format!("scale=-2:{h},format=yuv420p")]);
                    }
                } else {
                    cmd.args(["-vf", "format=yuv420p"]);
                }
            }
        }

        cmd.args(["-an", "-fps_mode", "cfr", "-r", &fps.to_string()])
            .args(&enc_args)
            .args(["-f", "mpegts", "-mpegts_flags", "+resend_headers"]);

        if stream_to_stdout {
            cmd.arg("pipe:1")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
        } else {
            let out = file_output.ok_or_else(|| "Missing output file path".to_string())?;
            cmd.arg(out)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
        }

        cmd.spawn()
            .map_err(|e| format!("Failed to spawn FFmpeg ({mode}): {e}"))
    };

    if try_ddagrab {
        // 0. If HDR-to-SDR tone mapping is enabled, try 16-bit HDR capture + Hable tone mapping first
        if settings.capture.hdr_to_sdr {
            if let Ok(mut child) = try_spawn("ddagrab_hdr") {
                std::thread::sleep(Duration::from_millis(500));
                if let Ok(None) = child.try_wait() {
                    return Ok((child, "DXGI HDR→SDR Tone-Mapped".to_string()));
                }
            }
        }

        // 1. Try zero-copy GPU D3D11 for NVIDIA NVENC & AMD AMF at native resolution
        if !needs_scale && !settings.capture.hdr_to_sdr && matches!(encoder, "h264_nvenc" | "h264_amf") {
            if let Ok(mut child) = try_spawn("ddagrab_zc") {
                std::thread::sleep(Duration::from_millis(450));
                if let Ok(None) = child.try_wait() {
                    return Ok((child, "DXGI Zero-Copy GPU".to_string()));
                }
            }
        }

        // 2. Fallback: ddagrab + hwdownload (supports all GPUs: AMD AMF, Intel QSV, NVENC scaled, x264)
        if let Ok(mut child) = try_spawn("ddagrab_hw") {
            std::thread::sleep(Duration::from_millis(450));
            if let Ok(None) = child.try_wait() {
                return Ok((child, "DXGI Desktop Duplication".to_string()));
            }
        }
    }

    // 3. Final fallback: gdigrab
    let child = try_spawn("gdigrab")?;
    Ok((child, "GDI Capture (Fallback)".to_string()))
}

fn mux_decoupled_clip(
    video_ts: &Path,
    app_pcms: &[(String, PathBuf)],
    mic_pcm: Option<&Path>,
    audio_mode: &AudioMode,
    trim_tail_secs: Option<f64>,
    out_path: &Path,
) -> Result<(), String> {
    let temp_mux = out_path.with_file_name(format!(".pf_mux_{}.mp4", uuid::Uuid::new_v4()));

    let mut cmd = ffmpeg::cmd_hidden("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(video_ts);

    let mut sources: Vec<(usize, String)> = Vec::new();
    let mut next_idx = 1usize;
    for (label, pcm_path) in app_pcms {
        cmd.args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(pcm_path);
        sources.push((next_idx, label.clone()));
        next_idx += 1;
    }
    if let Some(mp) = mic_pcm {
        cmd.args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(mp);
        sources.push((next_idx, "Microphone".to_string()));
    }

    let want_separate = matches!(
        audio_mode,
        AudioMode::SystemAndMicSeparate | AudioMode::PerApp
    );

    let track_count: u32 = if sources.is_empty() {
        cmd.args(["-map", "0:v:0", "-c:v", "copy"]);
        0
    } else if sources.len() == 1 {
        let (idx, ref label) = sources[0];
        cmd.args([
            "-map",
            "0:v:0",
            "-map",
            &format!("{idx}:a:0"),
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-metadata:s:a:0",
            &format!("handler_name={label}"),
            "-metadata:s:a:0",
            &format!("title={label}"),
            "-shortest",
        ]);
        1
    } else if want_separate {
        let mut fc_parts: Vec<String> = Vec::new();
        let mut mix_inputs = String::new();
        for (k, (idx, _)) in sources.iter().enumerate() {
            fc_parts.push(format!("[{idx}:a]asplit=2[m{k}][t{k}]"));
            mix_inputs.push_str(&format!("[m{k}]"));
        }
        fc_parts.push(format!(
            "{mix_inputs}amix=inputs={}:duration=first:normalize=0:dropout_transition=0[mixed]",
            sources.len()
        ));
        let fc = fc_parts.join(";");
        cmd.args(["-filter_complex", &fc, "-map", "0:v:0", "-map", "[mixed]"]);
        for k in 0..sources.len() {
            cmd.args(["-map", &format!("[t{k}]")]);
        }
        cmd.args([
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-metadata:s:a:0",
            "handler_name=Mixed Audio",
            "-metadata:s:a:0",
            "title=Mixed Audio",
        ]);
        for (k, (_, label)) in sources.iter().enumerate() {
            let out_idx = k + 1;
            cmd.args([
                &format!("-metadata:s:a:{out_idx}"),
                &format!("handler_name={label}"),
                &format!("-metadata:s:a:{out_idx}"),
                &format!("title={label}"),
            ]);
        }
        cmd.arg("-shortest");
        (sources.len() + 1) as u32
    } else {
        let mut mix_inputs = String::new();
        for (idx, _) in &sources {
            mix_inputs.push_str(&format!("[{idx}:a]"));
        }
        let fc = format!(
            "{mix_inputs}amix=inputs={}:duration=first:normalize=0:dropout_transition=0[aout]",
            sources.len()
        );
        cmd.args([
            "-filter_complex",
            &fc,
            "-map",
            "0:v:0",
            "-map",
            "[aout]",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-metadata:s:a:0",
            "handler_name=Mixed Audio",
            "-metadata:s:a:0",
            "title=Mixed Audio",
            "-shortest",
        ]);
        1
    };

    cmd.args(["-movflags", "+faststart"]).arg(&temp_mux);
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to mux clip: {e}"))?;

    if !out.status.success() {
        let _ = fs::remove_file(&temp_mux);
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!("Mux failed: {}", stderr.trim()));
    }

    if let Some(target_secs) = trim_tail_secs {
        let actual_ms = ffmpeg::probe_media(&temp_mux)
            .map(|p| p.duration_ms)
            .unwrap_or(0);
        let actual_secs = actual_ms as f64 / 1000.0;
        if actual_secs > target_secs + 1.2 {
            let start_offset = (actual_secs - target_secs).max(0.0);
            let mut trim_cmd = ffmpeg::cmd_hidden("ffmpeg");
            trim_cmd
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-ss",
                    &format!("{start_offset:.3}"),
                    "-i",
                ])
                .arg(&temp_mux)
                .args(["-map", "0", "-c", "copy", "-avoid_negative_ts", "make_zero"]);
            if track_count == 3 {
                trim_cmd.args([
                    "-metadata:s:a:0",
                    "handler_name=Mixed Audio",
                    "-metadata:s:a:1",
                    "handler_name=Game Audio",
                    "-metadata:s:a:2",
                    "handler_name=Microphone",
                ]);
            }
            trim_cmd.args(["-movflags", "+faststart"]).arg(out_path);
            if let Ok(o) = trim_cmd.output() {
                if o.status.success() {
                    let _ = fs::remove_file(&temp_mux);
                    return Ok(());
                }
            }
        }
    }

    fs::rename(&temp_mux, out_path).map_err(|e| format!("Failed to finalize clip: {e}"))
}

fn graceful_stop_ffmpeg(child: &mut Child) {
    if let Some(ref mut stdin) = child.stdin {
        let _ = stdin.write_all(b"q\n");
        let _ = stdin.flush();
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_keyframe_pkt(pid: u16) -> [u8; TS_PACKET_SIZE] {
        let mut p = [0u8; TS_PACKET_SIZE];
        p[0] = TS_SYNC_BYTE;
        p[1] = 0x40 | ((pid >> 8) as u8 & 0x1F);
        p[2] = (pid & 0xFF) as u8;
        p[3] = 0x30; // AFC = 3 (adaptation + payload)
        p[4] = 1; // adaptation length
        p[5] = 0x40; // RAI bit set!
        p
    }

    fn make_data_pkt(pid: u16) -> [u8; TS_PACKET_SIZE] {
        let mut p = [0u8; TS_PACKET_SIZE];
        p[0] = TS_SYNC_BYTE;
        p[1] = (pid >> 8) as u8 & 0x1F;
        p[2] = (pid & 0xFF) as u8;
        p[3] = 0x10; // payload only
        p
    }

    #[test]
    fn video_ram_ring_splits_gops_and_prunes_old() {
        let mut ring = VideoRamRing::new(5, 20);
        let t0 = Instant::now();
        let kf = make_keyframe_pkt(0x0100);
        let df = make_data_pkt(0x0100);

        for sec in 0..15u64 {
            let ts = t0 + Duration::from_secs(sec);
            ring.push_ts_packet(&kf, ts);
            ring.push_ts_packet(&df, ts + Duration::from_millis(100));
        }

        // max_duration = 5 + 5 = 10s, so oldest GOPs beyond 10s must have been pruned
        assert!(ring.gop_count() <= 12);
        assert!(ring.gop_count() >= 10);
        let snap = ring.snapshot_last_seconds(5).expect("snapshot");
        assert!(snap.0.len() >= TS_PACKET_SIZE * 2);
        assert!(snap.2 > snap.1);
    }
}

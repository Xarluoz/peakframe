use crate::audio::AudioRamRing;
use crate::commands::{self, AppState};
use crate::models::{
    AppSettings, AudioPrediction, AutoClipStatus, AutoTriggerLog, ModelDownloadProgress,
    VoiceTestResult,
};
use crate::settings;
use crate::speech::{self, OfflineSpeechEngine, SPEECH_WINDOW_SAMPLES};
use crate::windows_util;
use chrono::Local;
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use tract_onnx::prelude::*;
use uuid::Uuid;

pub const YAMNET_MODEL_URL: &str =
    "https://huggingface.co/bragigmbh/yamnet-onnx/resolve/main/yamnet_wave15600.onnx";
const YAMNET_SAMPLES: usize = 15_600; // 0.975s @ 16kHz

// AudioSet YAMNet class indices for Laughter & Cheering family
const LAUGHTER_CLASS_IDS: &[usize] = &[
    13, // Laughter
    14, // Baby laughter
    15, // Giggle
    16, // Snicker
    17, // Chuckle, chortle
    18, // Belly laugh
    19, // Cackle
    66, // Cheering
    67, // Applause
];

type RunnableYamnet = SimplePlan<TypedFact, Box<dyn TypedOp>, Graph<TypedFact, Box<dyn TypedOp>>>;

pub struct YamnetClassifier {
    plan: RunnableYamnet,
}

impl YamnetClassifier {
    pub fn load(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Err("YAMNet model file not found.".to_string());
        }
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .map_err(|e| format!("YAMNet load failed: {e}"))?
            .with_input_fact(0, InferenceFact::dt_shape(f32::datum_type(), tvec!(YAMNET_SAMPLES)))
            .map_err(|e| format!("YAMNet input shape error: {e}"))?
            .into_optimized()
            .map_err(|e| format!("YAMNet optimize failed: {e}"))?
            .into_runnable()
            .map_err(|e| format!("YAMNet runnable failed: {e}"))?;
        Ok(Self { plan })
    }

    /// Runs local CPU inference with Automatic Gain Normalization (AGC) for quiet headset mics.
    /// Returns `(noisy_or_laughter_prob, top_class_label, top_3_predictions)`.
    pub fn classify(
        &self,
        samples_16k: &[f32],
    ) -> Result<(f32, String, Vec<AudioPrediction>), String> {
        if samples_16k.len() != YAMNET_SAMPLES {
            return Err("Expected 15600 mono 16kHz samples.".to_string());
        }

        // AGC peak-normalization (up to 20x / +26 dB) so quiet headset mics match YAMNet's training level
        let max_abs = samples_16k
            .iter()
            .fold(0.0f32, |acc, &x| acc.max(x.abs()));
        let gain = if max_abs > 0.004 {
            (0.85 / max_abs).min(20.0)
        } else {
            1.0
        };
        let normalized: Vec<f32> = samples_16k
            .iter()
            .map(|&x| (x * gain).clamp(-1.0, 1.0))
            .collect();

        let input = tract_ndarray::Array1::from_vec(normalized).into_tensor();
        let outputs = self
            .plan
            .run(tvec!(input.into()))
            .map_err(|e| format!("YAMNet inference failed: {e}"))?;
        let scores = outputs[0]
            .to_array_view::<f32>()
            .map_err(|e| format!("YAMNet output parse failed: {e}"))?;

        let slice = scores.as_slice().unwrap_or(&[]);
        if slice.len() < 521 {
            return Ok((0.0, "Unknown".to_string(), vec![]));
        }

        // Aggregate per-class max across frames
        let frames = slice.len() / 521;
        let mut class_max = [0.0f32; 521];
        for f in 0..frames {
            let base = f * 521;
            for c in 0..521 {
                let p = slice[base + c].clamp(0.0, 1.0);
                if p > class_max[c] {
                    class_max[c] = p;
                }
            }
        }

        // Noisy-OR across all Laughter/Giggle/Chuckle/Belly-laugh/Cheering subclasses so
        // probability split across multiple laughter labels combines cleanly!
        let mut prod_not_laugh = 1.0f32;
        for &cid in LAUGHTER_CLASS_IDS {
            prod_not_laugh *= 1.0 - class_max[cid];
        }
        let laugh_score = (1.0 - prod_not_laugh).clamp(0.0, 1.0);

        // Extract Top-3 predictions for the live Auto-Clip diagnostic readout
        let mut ranked: Vec<(usize, f32)> = class_max.iter().copied().enumerate().collect();
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let top_predictions: Vec<AudioPrediction> = ranked
            .iter()
            .take(3)
            .filter(|(_, s)| *s >= 0.02)
            .map(|(idx, s)| AudioPrediction {
                label: friendly_audioset_label(*idx).to_string(),
                score: (s * 100.0).round() / 100.0,
            })
            .collect();

        let top_label = top_predictions
            .first()
            .map(|p| p.label.clone())
            .unwrap_or_else(|| "Silence".to_string());

        Ok((laugh_score, top_label, top_predictions))
    }
}

fn friendly_audioset_label(idx: usize) -> &'static str {
    match idx {
        0 => "Speech",
        1 => "Child speech",
        2 => "Conversation",
        3 => "Narration",
        4 => "Babbling",
        5 => "Speech synth",
        6 => "Shout",
        7 => "Bellow",
        8 => "Whoop",
        9 => "Yell",
        11 => "Screaming",
        12 => "Whispering",
        13 => "Laughter",
        14 => "Baby laughter",
        15 => "Giggle",
        16 => "Snicker",
        17 => "Chuckle",
        18 => "Belly laugh",
        19 => "Cackle",
        20..=23 => "Crying / Sobbing",
        24..=27 => "Singing",
        33 => "Breathing",
        34 => "Wheeze",
        35 => "Snoring",
        36 => "Gasp",
        37 => "Pant",
        38 => "Snort",
        42 => "Cough",
        43 => "Throat clearing",
        44 => "Sneeze",
        45 => "Sniff",
        56..=62 => "Clapping / Hands",
        63..=65 => "Crowd",
        66 => "Cheering",
        67 => "Applause",
        68 => "Chatter",
        132..=137 => "Music",
        373..=378 => "Keyboard / Click",
        494 => "Silence",
        500..=505 => "Inside / Room",
        506..=512 => "White noise",
        _ => "Ambient",
    }
}

pub struct AutoClipRuntime {
    pub mic_test_ring: Option<AudioRamRing>,
    pub mic_test_active: bool,
    pub voice_test_recording: bool,
    pub voice_test_started_at: Option<Instant>,
    pub mic_test_error: Option<String>,
    pub mic_level_db: f32,
    pub laughter_score: f32,
    pub top_audio_class: String,
    pub top_predictions: Vec<AudioPrediction>,
    pub yamnet: Option<Arc<YamnetClassifier>>,
    pub speech: Option<Arc<OfflineSpeechEngine>>,
    pub cached_yamnet_installed: bool,
    pub cached_installed_speech_models: Vec<String>,
    pub speech_error: Option<String>,
    pub last_voice_transcript: Option<String>,
    pub last_voice_matched_phrase: Option<String>,
    pub last_voice_matched_at: Option<Instant>,
    pub last_voice_latency_ms: Option<u64>,
    pub last_trigger_at: Option<Instant>,
    pub pending_after_roll: Option<String>,
    pub recent_triggers: VecDeque<AutoTriggerLog>,
    pub active_downloads: HashMap<String, ModelDownloadProgress>,
}

impl Default for AutoClipRuntime {
    fn default() -> Self {
        Self {
            mic_test_ring: None,
            mic_test_active: false,
            voice_test_recording: false,
            voice_test_started_at: None,
            mic_test_error: None,
            mic_level_db: -60.0,
            laughter_score: 0.0,
            top_audio_class: "Idle".to_string(),
            top_predictions: Vec::new(),
            yamnet: None,
            speech: None,
            cached_yamnet_installed: false,
            cached_installed_speech_models: Vec::new(),
            speech_error: None,
            last_voice_transcript: None,
            last_voice_matched_phrase: None,
            last_voice_matched_at: None,
            last_voice_latency_ms: None,
            last_trigger_at: None,
            pending_after_roll: None,
            recent_triggers: VecDeque::with_capacity(25),
            active_downloads: HashMap::new(),
        }
    }
}

pub struct AutoClipEngine {
    pub runtime: Arc<Mutex<AutoClipRuntime>>,
    stop_flag: Arc<AtomicBool>,
}

impl AutoClipEngine {
    pub fn new(initial_speech_model: String) -> Self {
        let rt = Arc::new(Mutex::new(AutoClipRuntime::default()));

        // Load AI models & prime installation cache asynchronously at startup so window opens instantaneously!
        let rt_bg = rt.clone();
        std::thread::spawn(move || {
            let yam_path = settings::yamnet_model_path();
            let yam_installed = yam_path.exists();
            let installed_speech = speech::installed_speech_models();
            {
                let mut g = rt_bg.lock();
                g.cached_yamnet_installed = yam_installed;
                g.cached_installed_speech_models = installed_speech.clone();
            }
            if yam_installed {
                if let Ok(clf) = YamnetClassifier::load(&yam_path) {
                    rt_bg.lock().yamnet = Some(Arc::new(clf));
                }
            }
            if installed_speech.iter().any(|id| id == &initial_speech_model) {
                match OfflineSpeechEngine::load(&initial_speech_model) {
                    Ok(eng) => {
                        let mut g = rt_bg.lock();
                        g.speech = Some(Arc::new(eng));
                        g.speech_error = None;
                    }
                    Err(err) => {
                        rt_bg.lock().speech_error = Some(err);
                    }
                }
            }
        });

        Self {
            runtime: rt,
            stop_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Re-scans local model directory on disk and updates the in-memory status cache.
    /// Call only after install/delete/download/load actions — never during 350ms status polls!
    pub fn refresh_installed_cache(&self) {
        let yam_installed = settings::yamnet_model_path().exists();
        let installed_speech = speech::installed_speech_models();
        let mut g = self.runtime.lock();
        g.cached_yamnet_installed = yam_installed;
        g.cached_installed_speech_models = installed_speech;
    }

    pub fn is_downloading(&self, model_id: &str) -> bool {
        self.runtime.lock().active_downloads.contains_key(model_id)
    }

    pub fn active_downloads_snapshot(&self) -> HashMap<String, ModelDownloadProgress> {
        self.runtime.lock().active_downloads.clone()
    }

    pub fn set_download_progress(
        &self,
        app: &AppHandle,
        model_id: &str,
        stage: &str,
        downloaded_bytes: u64,
        total_bytes: u64,
    ) {
        let percent = if total_bytes > 0 {
            ((downloaded_bytes.saturating_mul(100)) / total_bytes).min(100) as u8
        } else {
            0
        };
        let progress = ModelDownloadProgress {
            model_id: model_id.to_string(),
            stage: stage.to_string(),
            downloaded_bytes,
            total_bytes,
            percent,
        };
        let snapshot = {
            let mut g = self.runtime.lock();
            g.active_downloads.insert(model_id.to_string(), progress);
            g.active_downloads.clone()
        };
        let _ = app.emit("model:download-progress", snapshot);
    }

    pub fn clear_download_progress(&self, app: &AppHandle, model_id: &str) {
        let snapshot = {
            let mut g = self.runtime.lock();
            g.active_downloads.remove(model_id);
            g.active_downloads.clone()
        };
        let _ = app.emit("model:download-progress", snapshot);
    }

    pub fn reload_yamnet(&self) -> Result<(), String> {
        let model_path = settings::yamnet_model_path();
        let clf = YamnetClassifier::load(&model_path)?;
        let mut g = self.runtime.lock();
        g.yamnet = Some(Arc::new(clf));
        g.cached_yamnet_installed = true;
        Ok(())
    }

    pub fn unload_yamnet(&self) {
        self.runtime.lock().yamnet = None;
    }

    pub fn reload_speech(&self, model_id: &str) -> Result<(), String> {
        // Drop previous server first to free RAM/VRAM before spawning the new one
        self.runtime.lock().speech = None;
        let res = OfflineSpeechEngine::load(model_id);
        let installed_speech = speech::installed_speech_models();
        match res {
            Ok(eng) => {
                let mut g = self.runtime.lock();
                g.speech = Some(Arc::new(eng));
                g.speech_error = None;
                g.cached_installed_speech_models = installed_speech;
                Ok(())
            }
            Err(err) => {
                let mut g = self.runtime.lock();
                g.speech_error = Some(err.clone());
                g.cached_installed_speech_models = installed_speech;
                Err(err)
            }
        }
    }

    pub fn unload_speech(&self) {
        let mut g = self.runtime.lock();
        g.speech = None;
        g.speech_error = None;
    }

    pub fn loaded_speech_model_id(&self) -> Option<String> {
        self.runtime
            .lock()
            .speech
            .as_ref()
            .map(|s| s.model_id.clone())
    }

    pub fn is_yamnet_loaded(&self) -> bool {
        self.runtime.lock().yamnet.is_some()
    }

    pub fn remove_clip_from_recent(&self, clip_id: &str) {
        self.runtime
            .lock()
            .recent_triggers
            .retain(|log| log.clip_id.as_deref() != Some(clip_id));
    }

    /// Starts a live in-app Microphone & Voice Command test session (works even when Replay Buffer is stopped).
    pub fn start_mic_test(&self, cfg: &AppSettings, buffer_running: bool) -> Result<(), String> {
        {
            let mut rt = self.runtime.lock();
            rt.mic_test_error = None;
            rt.last_voice_matched_phrase = None;
            rt.last_voice_matched_at = None;

            if cfg.capture.mic_muted {
                let msg = "Microphone is muted in PeakFrame Audio settings.".to_string();
                rt.mic_test_error = Some(msg.clone());
                return Err(msg);
            }

            if buffer_running {
                let old = rt.mic_test_ring.take();
                rt.mic_test_active = true;
                drop(rt);
                if let Some(ring) = old {
                    ring.stop();
                }
                return Ok(());
            }

            if rt.mic_test_ring.is_some() {
                rt.mic_test_active = true;
                return Ok(());
            }
        }

        // Open audio device WITHOUT holding the runtime mutex so status() and workers never stall!
        match AudioRamRing::start_mic(cfg.capture.mic_device.clone(), 5, cfg.capture.mic_volume) {
            Ok(ring) => {
                let mut rt = self.runtime.lock();
                let replaced = rt.mic_test_ring.replace(ring);
                rt.mic_test_active = true;
                drop(rt);
                if let Some(old) = replaced {
                    old.stop();
                }
                Ok(())
            }
            Err(err) => {
                let mut rt = self.runtime.lock();
                rt.mic_test_error = Some(err.clone());
                rt.mic_test_active = false;
                Err(err)
            }
        }
    }

    pub fn stop_mic_test(&self) {
        let old_ring = {
            let mut rt = self.runtime.lock();
            rt.mic_test_active = false;
            rt.voice_test_recording = false;
            rt.voice_test_started_at = None;
            rt.mic_test_error = None;
            rt.mic_test_ring.take()
        };
        // Stop/join audio threads outside the runtime lock!
        if let Some(ring) = old_ring {
            ring.stop();
        }
    }

    /// Starts an explicit, user-triggered voice command test capture.
    /// Pauses the automatic background voice worker so ambient speech cannot race with the test.
    pub fn start_voice_command_test(
        &self,
        cfg: &AppSettings,
        buffer_running: bool,
    ) -> Result<(), String> {
        let target_model = cfg.auto_clip.voice_command_model.clone();
        if !speech::is_model_installed(&target_model) {
            return Err(format!(
                "Voice model '{}' is not installed yet. Download it first.",
                speech::model_display_label(&target_model)
            ));
        }

        // Auto-load the selected model if installed on disk but not currently loaded in RAM
        let needs_load = self
            .runtime
            .lock()
            .speech
            .as_ref()
            .map(|s| s.model_id != target_model)
            .unwrap_or(true);
        if needs_load {
            self.reload_speech(&target_model)?;
        }

        self.start_mic_test(cfg, buffer_running)?;

        let mut rt = self.runtime.lock();
        rt.voice_test_recording = true;
        rt.voice_test_started_at = Some(Instant::now());
        rt.speech_error = None;
        Ok(())
    }

    pub fn cancel_voice_command_test(&self) {
        let mut rt = self.runtime.lock();
        rt.voice_test_recording = false;
        rt.voice_test_started_at = None;
    }

    /// Stops the active voice command test capture, transcribes ONLY the recorded window,
    /// checks wake-phrase matching without saving a clip, and returns detailed diagnostics.
    pub fn finish_voice_command_test(&self, app: &AppHandle) -> Result<VoiceTestResult, String> {
        let state = app.state::<AppState>();
        let cfg = state.settings.lock().auto_clip.clone();

        let (started_at, stt_opt) = {
            let mut rt = self.runtime.lock();
            let started = rt.voice_test_started_at.take();
            rt.voice_test_recording = false;
            (started, rt.speech.clone())
        };

        let stt = stt_opt.ok_or_else(|| {
            "No voice command model is loaded. Download or load a model first.".to_string()
        })?;

        let elapsed_rec = started_at
            .map(|t| t.elapsed())
            .unwrap_or_else(|| Duration::from_millis(2500));
        let clamped_ms = (elapsed_rec.as_millis() as u64).clamp(450, 4000);
        let sample_count = ((clamped_ms as usize) * 16).clamp(7_200, 64_000);

        let (_, sample) = sample_mic_for_workers(app, &self.runtime, sample_count);
        let (_, samples) = sample.ok_or_else(|| {
            "Microphone stream unavailable. Check your mic selection in Settings → Audio."
                .to_string()
        })?;

        let max_abs = samples.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
        let peak_db = if max_abs > 1e-6 {
            ((20.0 * max_abs.log10()).clamp(-60.0, 0.0) * 10.0).round() / 10.0
        } else {
            -60.0
        };

        let t0 = Instant::now();
        let transcript = match stt.transcribe(
            &samples,
            &cfg.voice_command_language,
            &cfg.voice_command_phrases,
        ) {
            Ok(t) => t,
            Err(err) => {
                self.runtime.lock().speech_error = Some(err.clone());
                return Err(err);
            }
        };
        let elapsed_ms = t0.elapsed().as_millis() as u64;

        let matched_phrase = if transcript.is_empty() {
            None
        } else {
            speech::match_voice_command(&transcript, &cfg.voice_command_phrases)
        };

        let status = if matched_phrase.is_some() {
            "matched".to_string()
        } else if transcript.trim().is_empty() {
            "no_speech".to_string()
        } else {
            "no_match".to_string()
        };

        {
            let mut rt = self.runtime.lock();
            rt.speech_error = None;
            rt.last_voice_latency_ms = Some(elapsed_ms);
            if !transcript.is_empty() {
                rt.last_voice_transcript = Some(transcript.clone());
            }
            if let Some(ref m) = matched_phrase {
                rt.last_voice_matched_phrase = Some(m.clone());
                rt.last_voice_matched_at = Some(Instant::now());
            } else {
                rt.last_voice_matched_phrase = None;
                rt.last_voice_matched_at = None;
            }
        }

        let _ = app.emit("autoclip:updated", ());

        Ok(VoiceTestResult {
            transcript,
            matched_phrase,
            elapsed_ms,
            peak_db,
            audio_duration_ms: clamped_ms,
            model_id: stt.model_id.clone(),
            model_label: speech::model_display_label(&stt.model_id).to_string(),
            language: cfg.voice_command_language,
            status,
        })
    }

    pub fn start_workers(&self, app: AppHandle) {
        // 1. Mic Hype + YAMNet Laughter AI Worker
        let rt_mic = self.runtime.clone();
        let stop_mic = self.stop_flag.clone();
        let app_mic = app.clone();
        std::thread::spawn(move || {
            run_mic_worker(app_mic, rt_mic, stop_mic);
        });

        // 2. Offline Voice Command Worker ("PeakFrame, clip that")
        let rt_voice = self.runtime.clone();
        let stop_voice = self.stop_flag.clone();
        std::thread::spawn(move || {
            run_voice_command_worker(app, rt_voice, stop_voice);
        });
    }

    pub fn status(&self, app: &AppHandle) -> AutoClipStatus {
        let state = app.state::<AppState>();
        let cfg = state.settings.lock().auto_clip.clone();
        let buffer_running = state.capture.lock().is_buffer_running();
        let rt = self.runtime.lock();

        let cooldown_remaining_secs = rt
            .last_trigger_at
            .map(|t| {
                let elapsed = t.elapsed().as_secs() as u32;
                cfg.cooldown_secs.saturating_sub(elapsed)
            })
            .unwrap_or(0);

        let last_voice_matched_phrase = if rt
            .last_voice_matched_at
            .map(|t| t.elapsed() < Duration::from_secs(6))
            .unwrap_or(false)
        {
            rt.last_voice_matched_phrase.clone()
        } else {
            None
        };

        let model_id = cfg.voice_command_model.clone();
        // Use in-memory cached installation state so frequent UI polls do ZERO disk I/O!
        let speech_model_installed = rt
            .cached_installed_speech_models
            .iter()
            .any(|id| id == &model_id);
        let speech_loaded_matches = rt
            .speech
            .as_ref()
            .map(|s| s.model_id == model_id)
            .unwrap_or(false);
        let speech_engine_backend = rt
            .speech
            .as_ref()
            .filter(|s| s.model_id == model_id)
            .map(|s| s.backend_label.clone())
            .unwrap_or_else(|| {
                if speech_model_installed {
                    "Installed (Not Loaded)".to_string()
                } else {
                    "Not Installed".to_string()
                }
            });

        AutoClipStatus {
            active: cfg.enabled && buffer_running,
            mic_test_active: rt.mic_test_active,
            voice_test_recording: rt.voice_test_recording,
            mic_test_error: rt.mic_test_error.clone(),
            mic_level_db: rt.mic_level_db,
            laughter_score: (rt.laughter_score * 100.0).round() / 100.0,
            top_audio_class: rt.top_audio_class.clone(),
            top_predictions: rt.top_predictions.clone(),
            yamnet_installed: rt.cached_yamnet_installed,
            yamnet_loaded: rt.yamnet.is_some(),
            speech_model_installed,
            speech_model_loaded: speech_loaded_matches,
            installed_speech_models: rt.cached_installed_speech_models.clone(),
            speech_model_id: model_id.clone(),
            speech_model_label: speech::model_display_label(&model_id).to_string(),
            speech_engine_backend,
            speech_error: rt.speech_error.clone(),
            last_voice_transcript: rt.last_voice_transcript.clone(),
            last_voice_matched_phrase,
            last_voice_latency_ms: rt.last_voice_latency_ms,
            cooldown_remaining_secs,
            pending_after_roll: rt.pending_after_roll.clone(),
            recent_triggers: rt.recent_triggers.iter().cloned().collect(),
            active_downloads: rt.active_downloads.clone(),
        }
    }

    pub fn trigger_event(
        &self,
        app: &AppHandle,
        game_name: String,
        label: String,
        detail: String,
        ignore_enabled_check: bool,
        after_roll_override: Option<u32>,
    ) -> Result<(), String> {
        dispatch_auto_trigger(
            app,
            &self.runtime,
            game_name,
            label,
            detail,
            ignore_enabled_check,
            after_roll_override,
        )
    }

    pub fn shutdown(&self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.stop_mic_test();
        // Drop Whisper child server cleanly on app exit
        self.runtime.lock().speech = None;
    }
}

fn sample_mic_rms_only(
    app: &AppHandle,
    runtime: &Arc<Mutex<AutoClipRuntime>>,
) -> (bool, Option<f32>) {
    let state = app.state::<AppState>();
    let (buffer_running, cap_db) = {
        let cap = state.capture.lock();
        (cap.is_buffer_running(), cap.mic_live_rms_db())
    };
    if cap_db.is_some() {
        return (buffer_running, cap_db);
    }
    let test_db = runtime
        .lock()
        .mic_test_ring
        .as_ref()
        .map(|ring| ring.live_rms_db());
    (buffer_running, test_db)
}

fn sample_mic_for_workers(
    app: &AppHandle,
    runtime: &Arc<Mutex<AutoClipRuntime>>,
    count: usize,
) -> (bool, Option<(f32, Vec<f32>)>) {
    let state = app.state::<AppState>();
    let (buffer_running, cap_sample) = {
        let cap = state.capture.lock();
        (cap.is_buffer_running(), cap.mic_live_sample(count))
    };
    if cap_sample.is_some() {
        return (buffer_running, cap_sample);
    }
    let test_sample = runtime
        .lock()
        .mic_test_ring
        .as_ref()
        .map(|ring| ring.live_rms_and_mono_16k(count));
    (buffer_running, test_sample)
}

fn dispatch_auto_trigger(
    app: &AppHandle,
    runtime: &Arc<Mutex<AutoClipRuntime>>,
    game_name: String,
    label: String,
    detail: String,
    ignore_enabled_check: bool,
    after_roll_override: Option<u32>,
) -> Result<(), String> {
    let state = app.state::<AppState>();
    let cfg = state.settings.lock().auto_clip.clone();
    if !ignore_enabled_check && !cfg.enabled {
        return Ok(());
    }
    if !state.capture.lock().is_buffer_running() {
        return Err("Replay buffer must be running for Auto-Clip to save highlights.".to_string());
    }

    let after_roll = after_roll_override.unwrap_or(cfg.after_roll_secs);

    {
        let mut rt = runtime.lock();
        if rt.pending_after_roll.is_some() {
            return Ok(());
        }
        if !ignore_enabled_check {
            if let Some(prev) = rt.last_trigger_at {
                if prev.elapsed() < Duration::from_secs(cfg.cooldown_secs as u64) {
                    return Ok(());
                }
            }
        }
        rt.last_trigger_at = Some(Instant::now());
        rt.pending_after_roll = Some(if after_roll > 0 {
            format!("Saving Auto · {label} in {after_roll}s...")
        } else {
            format!("Saving Auto · {label}...")
        });
    }

    let _ = app.emit("autoclip:updated", ());

    let app_c = app.clone();
    let rt_c = runtime.clone();
    std::thread::spawn(move || {
        if after_roll > 0 {
            std::thread::sleep(Duration::from_secs(after_roll as u64));
        }

        let trigger_tag = format!("Auto · {label}");
        let save_res = commands::perform_save_clip_with_trigger(
            &app_c,
            Some(trigger_tag.clone()),
            if game_name.is_empty() || game_name == "Desktop" {
                None
            } else {
                Some(game_name.clone())
            },
        );

        let clip_id = save_res.ok().map(|c| c.id);
        let log_entry = AutoTriggerLog {
            id: Uuid::new_v4().to_string(),
            timestamp: Local::now().to_rfc3339(),
            game_name,
            trigger_label: trigger_tag,
            detail,
            clip_id,
        };

        {
            let mut rt = rt_c.lock();
            rt.pending_after_roll = None;
            rt.recent_triggers.push_front(log_entry);
            while rt.recent_triggers.len() > 25 {
                rt.recent_triggers.pop_back();
            }
        }
        let _ = app_c.emit("autoclip:updated", ());
    });

    Ok(())
}

fn run_mic_worker(
    app: AppHandle,
    runtime: Arc<Mutex<AutoClipRuntime>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut hype_started_at: Option<Instant> = None;
    let mut last_ai_run = Instant::now() - Duration::from_secs(5);
    let mut smoothed_laugh = 0.0f32;

    while !stop_flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(120));

        let state = app.state::<AppState>();
        let cfg = state.settings.lock().auto_clip.clone();
        let (buffer_running, rms_opt) = sample_mic_rms_only(&app, &runtime);

        let Some(rms_db) = rms_opt else {
            let mut rt = runtime.lock();
            rt.mic_level_db = -60.0;
            rt.laughter_score = 0.0;
            rt.top_audio_class = "Idle".to_string();
            rt.top_predictions.clear();
            hype_started_at = None;
            smoothed_laugh = 0.0;
            continue;
        };

        runtime.lock().mic_level_db = (rms_db * 10.0).round() / 10.0;

        // 1. Voice / Hype Peak Detector (only triggers clip saves while Replay Buffer is running)
        if buffer_running && cfg.enabled && cfg.mic_hype_enabled {
            if rms_db >= cfg.mic_hype_threshold_db {
                let start = *hype_started_at.get_or_insert_with(Instant::now);
                if start.elapsed() >= Duration::from_millis(cfg.mic_hype_hold_ms as u64) {
                    hype_started_at = None;
                    let game = windows_util::active_window_title()
                        .unwrap_or_else(|| "Desktop".to_string());
                    let _ = dispatch_auto_trigger(
                        &app,
                        &runtime,
                        game,
                        "Voice Hype".to_string(),
                        format!("Mic peaked at {:.1} dB", rms_db),
                        false,
                        None,
                    );
                }
            } else {
                hype_started_at = None;
            }
        } else {
            hype_started_at = None;
        }

        // 2. Local YAMNet ONNX Laughter / Cheering AI (every ~420ms — only copies audio when above noise floor!)
        if last_ai_run.elapsed() >= Duration::from_millis(420) {
            last_ai_run = Instant::now();
            if rms_db < -46.0 {
                smoothed_laugh *= 0.4;
                let mut rt = runtime.lock();
                rt.laughter_score = smoothed_laugh;
                rt.top_audio_class = "Silence".to_string();
                rt.top_predictions.clear();
                continue;
            }

            let (_, sample_opt) = sample_mic_for_workers(&app, &runtime, YAMNET_SAMPLES);
            let Some((_, mono_16k)) = sample_opt else {
                continue;
            };

            let clf = runtime.lock().yamnet.clone();
            let Some(yamnet) = clf else {
                smoothed_laugh = 0.0;
                let mut rt = runtime.lock();
                rt.laughter_score = 0.0;
                rt.top_audio_class = if rt.cached_yamnet_installed {
                    "YAMNet Unloaded".to_string()
                } else {
                    "YAMNet Required".to_string()
                };
                rt.top_predictions.clear();
                continue;
            };

            let (raw_score, label, top3) = match yamnet.classify(&mono_16k) {
                Ok(res) => res,
                Err(_) => continue,
            };

            // 2-window EMA smoothing stabilizes laughter detection and suppresses 1-frame glitches
            smoothed_laugh = (raw_score * 0.65 + smoothed_laugh * 0.35).clamp(0.0, 1.0);

            {
                let mut rt = runtime.lock();
                rt.laughter_score = smoothed_laugh;
                rt.top_audio_class = label.clone();
                rt.top_predictions = top3;
            }

            if buffer_running
                && cfg.enabled
                && cfg.mic_laughter_enabled
                && smoothed_laugh >= cfg.mic_laughter_confidence
            {
                let game =
                    windows_util::active_window_title().unwrap_or_else(|| "Desktop".to_string());
                let _ = dispatch_auto_trigger(
                    &app,
                    &runtime,
                    game,
                    "Laughter".to_string(),
                    format!(
                        "AI confidence {}% ({label})",
                        (smoothed_laugh * 100.0).round() as u32
                    ),
                    false,
                    None,
                );
            }
        }
    }
}

/// VAD-gated offline Voice Command Worker ("PeakFrame, clip that" / custom wake phrases).
/// Runs 0.0% CPU while quiet and triggers immediate save (0s after-roll) on wake-phrase match.
fn run_voice_command_worker(
    app: AppHandle,
    runtime: Arc<Mutex<AutoClipRuntime>>,
    stop_flag: Arc<AtomicBool>,
) {
    let mut speaking = false;
    let mut speech_started_at: Option<Instant> = None;
    let mut last_transcribed_at = Instant::now() - Duration::from_secs(5);

    while !stop_flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(120));

        let state = app.state::<AppState>();
        let cfg = state.settings.lock().auto_clip.clone();
        let buffer_running = state.capture.lock().is_buffer_running();
        let (voice_test_recording, stt_opt) = {
            let rt = runtime.lock();
            (rt.voice_test_recording, rt.speech.clone())
        };

        // Check fast flags BEFORE copying any audio so idle/Auto-Clip page costs 0% CPU and 0 allocations!
        let listen_for_clips = buffer_running && cfg.enabled && cfg.voice_command_enabled;
        if !listen_for_clips || voice_test_recording {
            speaking = false;
            continue;
        }
        let Some(stt) = stt_opt else {
            continue;
        };

        let (_, rms_opt) = sample_mic_rms_only(&app, &runtime);
        let Some(rms_db) = rms_opt else {
            speaking = false;
            continue;
        };

        let now = Instant::now();
        // Tuned for real USB headset mic levels (-34 dB mean, -42 dB relaxed speech) while staying 0% CPU in quiet rooms
        let should_decode = if rms_db >= -44.0 {
            if !speaking {
                speaking = true;
                speech_started_at = Some(now);
            }
            speech_started_at
                .map(|s| now.duration_since(s) >= Duration::from_millis(900))
                .unwrap_or(false)
                && now.duration_since(last_transcribed_at) >= Duration::from_millis(1200)
        } else if speaking && rms_db < -48.0 {
            // Utterance just ended! Decode immediately if it lasted >= 350ms
            speaking = false;
            let dur_ok = speech_started_at
                .map(|s| now.duration_since(s) >= Duration::from_millis(350))
                .unwrap_or(false);
            speech_started_at = None;
            dur_ok && now.duration_since(last_transcribed_at) >= Duration::from_millis(600)
        } else {
            false
        };

        if !should_decode {
            continue;
        }
        let (_, sample) = sample_mic_for_workers(&app, &runtime, SPEECH_WINDOW_SAMPLES);
        let Some((_, samples)) = sample else {
            continue;
        };
        last_transcribed_at = Instant::now();

        let t0 = Instant::now();
        match stt.transcribe(
            &samples,
            &cfg.voice_command_language,
            &cfg.voice_command_phrases,
        ) {
            Ok(transcript) => {
                let elapsed_ms = t0.elapsed().as_millis() as u64;
                if transcript.len() >= 2 {
                    let matched =
                        speech::match_voice_command(&transcript, &cfg.voice_command_phrases);
                    {
                        let mut rt = runtime.lock();
                        rt.speech_error = None;
                        rt.last_voice_latency_ms = Some(elapsed_ms);
                        rt.last_voice_transcript = Some(transcript.clone());
                        if let Some(ref m) = matched {
                            rt.last_voice_matched_phrase = Some(m.clone());
                            rt.last_voice_matched_at = Some(Instant::now());
                        }
                    }
                    let _ = app.emit("autoclip:updated", ());

                    if let Some(matched_phrase) = matched {
                        let game = windows_util::active_window_title()
                            .unwrap_or_else(|| "Desktop".to_string());
                        // Save immediately (0s after-roll) since user spoke AFTER the moment!
                        let _ = dispatch_auto_trigger(
                            &app,
                            &runtime,
                            game,
                            "Voice Command".to_string(),
                            format!("Heard \"{transcript}\" (matched \"{matched_phrase}\")"),
                            false,
                            Some(0),
                        );
                    }
                }
            }
            Err(err) => {
                runtime.lock().speech_error = Some(err);
            }
        }
    }
}

pub fn download_yamnet_model_file_with_progress<F>(mut on_progress: F) -> Result<String, String>
where
    F: FnMut(u64, u64),
{
    let dst = settings::yamnet_model_path();
    let expected = 16_061_896u64;
    speech::download_file_curl_with_progress(
        YAMNET_MODEL_URL,
        &dst,
        5_000_000,
        180,
        "YAMNet AI",
        |dl| on_progress(dl.min(expected), expected),
    )?;
    Ok(dst.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yamnet_loads_and_classifies_with_top3_if_model_present() {
        let path = settings::yamnet_model_path();
        if !path.exists() {
            return;
        }
        let clf = YamnetClassifier::load(&path).expect("YAMNet should load via tract-onnx");
        let silence = vec![0.0f32; YAMNET_SAMPLES];
        let (laugh_score, label, top3) =
            clf.classify(&silence).expect("YAMNet should run inference");
        assert!(laugh_score >= 0.0 && laugh_score <= 1.0);
        assert!(!label.is_empty());
        assert!(!top3.is_empty());
    }
}

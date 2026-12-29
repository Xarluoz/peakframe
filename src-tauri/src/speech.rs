use crate::ffmpeg;
use crate::settings;
use parking_lot::Mutex;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

pub const SPEECH_WINDOW_SAMPLES: usize = 48_000; // 3.0s @ 16kHz mono

// Whisper.cpp GGML models (ggerganov/whisper.cpp on HuggingFace)
pub const WHISPER_BASE_EN_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin";
pub const WHISPER_SMALL_EN_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin";
pub const WHISPER_BASE_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin";
pub const WHISPER_SMALL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin";

// Whisper.cpp Windows runtime
const WHISPER_RELEASES_API: &str =
    "https://api.github.com/repos/ggml-org/whisper.cpp/releases?per_page=10";
const WHISPER_FALLBACK_ZIP: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";

// Sherpa-ONNX Windows x64 runtime (v2.0.4, statically linked CRT /MT, no-TTS for small ~31 MB download, hosted on HF CDN)
const SHERPA_RUNTIME_URL: &str =
    "https://huggingface.co/csukuangfj2/sherpa-onnx-libs/resolve/main/win64/2.0.4/sherpa-onnx-v2.0.4-win-x64-shared-MT-Release-no-tts.tar.bz2";

// Useful Sensors Moonshine English INT8 (variable-length attention, ~40-100ms CPU)
const MOONSHINE_TINY_EN_BASE_URL: &str =
    "https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-tiny-en-int8/resolve/main";
const MOONSHINE_BASE_EN_BASE_URL: &str =
    "https://huggingface.co/csukuangfj/sherpa-onnx-moonshine-base-en-int8/resolve/main";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeechRuntimeKind {
    SherpaOnnx,
    WhisperCpp,
}

#[derive(Debug, Clone, Copy)]
pub struct SpeechModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub short_label: &'static str,
    pub language_badge: &'static str,
    pub runtime: SpeechRuntimeKind,
    pub expected_size_label: &'static str,
    pub description: &'static str,
    pub recommended: bool,
}

pub const SPEECH_MODELS: &[SpeechModelSpec] = &[
    SpeechModelSpec {
        id: "moonshine-base-en",
        name: "Moonshine Base",
        short_label: "Moonshine Base (274 MB · Recommended)",
        language_badge: "English",
        runtime: SpeechRuntimeKind::SherpaOnnx,
        expected_size_label: "~274 MB",
        description: "Recommended — fast, high-accuracy speech recognition with variable-length encoder (~80ms CPU).",
        recommended: true,
    },
    SpeechModelSpec {
        id: "whisper-small",
        name: "Whisper Small (Q5)",
        short_label: "Whisper Small Q5 (181 MB · Recommended)",
        language_badge: "Multilingual",
        runtime: SpeechRuntimeKind::WhisperCpp,
        expected_size_label: "~181 MB",
        description: "Recommended — balanced multilingual Whisper, great for Turkish & English wake phrases.",
        recommended: true,
    },
    SpeechModelSpec {
        id: "moonshine-tiny-en",
        name: "Moonshine Tiny",
        short_label: "Moonshine Tiny (118 MB · Ultra-Fast)",
        language_badge: "English",
        runtime: SpeechRuntimeKind::SherpaOnnx,
        expected_size_label: "~118 MB",
        description: "Ultra-fast lightweight English voice command AI with variable-length attention (~40ms CPU).",
        recommended: false,
    },
    SpeechModelSpec {
        id: "whisper-small-en",
        name: "Whisper Small EN (Q5)",
        short_label: "Whisper Small EN (181 MB)",
        language_badge: "English",
        runtime: SpeechRuntimeKind::WhisperCpp,
        expected_size_label: "~181 MB",
        description: "High-accuracy English-only Whisper with wake-phrase prompt conditioning & short-window speedup.",
        recommended: false,
    },
    SpeechModelSpec {
        id: "whisper-base-en",
        name: "Whisper Base EN (Q5)",
        short_label: "Whisper Base EN (57 MB · Lightweight)",
        language_badge: "English",
        runtime: SpeechRuntimeKind::WhisperCpp,
        expected_size_label: "~57 MB",
        description: "Compact English-only Whisper with wake-phrase prompt conditioning & fast decoding.",
        recommended: false,
    },
    SpeechModelSpec {
        id: "whisper-base",
        name: "Whisper Base (Q5)",
        short_label: "Whisper Base Q5 (57 MB · Lightweight)",
        language_badge: "Multilingual",
        runtime: SpeechRuntimeKind::WhisperCpp,
        expected_size_label: "~57 MB",
        description: "Ultra-fast lightweight multilingual Whisper with wake-phrase prompt conditioning.",
        recommended: false,
    },
];

pub fn find_model_spec(model_id: &str) -> Option<&'static SpeechModelSpec> {
    let canonical = canonical_model_id(model_id);
    SPEECH_MODELS.iter().find(|m| m.id == canonical)
}

pub fn canonical_model_id(raw: &str) -> &str {
    match raw {
        "small" | "whisper-small" => "whisper-small",
        "base" | "whisper-base" => "whisper-base",
        "base.en" | "whisper-base-en" => "whisper-base-en",
        "small.en" | "whisper-small-en" => "whisper-small-en",
        "moonshine-tiny-en" => "moonshine-tiny-en",
        "moonshine-base-en" => "moonshine-base-en",
        other => other,
    }
}

pub fn is_valid_model_id(model_id: &str) -> bool {
    find_model_spec(model_id).is_some()
}

pub fn model_display_label(model_id: &str) -> &'static str {
    find_model_spec(model_id)
        .map(|s| s.short_label)
        .unwrap_or("Moonshine Base (274 MB · Recommended)")
}

/// Returns `(url, min_bytes, expected_bytes)` for Whisper GGML models.
fn whisper_download_info(model_id: &str) -> Option<(&'static str, u64, u64)> {
    match canonical_model_id(model_id) {
        "whisper-base-en" => Some((WHISPER_BASE_EN_URL, 45_000_000, 59_721_011)),
        "whisper-small-en" => Some((WHISPER_SMALL_EN_URL, 150_000_000, 190_098_681)),
        "whisper-base" => Some((WHISPER_BASE_URL, 45_000_000, 59_707_625)),
        "whisper-small" => Some((WHISPER_SMALL_URL, 150_000_000, 190_085_487)),
        _ => None,
    }
}

/// Returns `Vec<(filename, url, min_bytes, expected_bytes)>` for multi-file Sherpa-ONNX models.
fn sherpa_model_files(model_id: &str) -> Option<Vec<(&'static str, String, u64, u64)>> {
    match canonical_model_id(model_id) {
        "moonshine-tiny-en" => Some(vec![
            (
                "preprocess.onnx",
                format!("{MOONSHINE_TINY_EN_BASE_URL}/preprocess.onnx"),
                4_000_000,
                6_800_738,
            ),
            (
                "encode.int8.onnx",
                format!("{MOONSHINE_TINY_EN_BASE_URL}/encode.int8.onnx"),
                12_000_000,
                18_249_187,
            ),
            (
                "uncached_decode.int8.onnx",
                format!("{MOONSHINE_TINY_EN_BASE_URL}/uncached_decode.int8.onnx"),
                40_000_000,
                53_216_096,
            ),
            (
                "cached_decode.int8.onnx",
                format!("{MOONSHINE_TINY_EN_BASE_URL}/cached_decode.int8.onnx"),
                35_000_000,
                45_264_830,
            ),
            (
                "tokens.txt",
                format!("{MOONSHINE_TINY_EN_BASE_URL}/tokens.txt"),
                100_000,
                436_688,
            ),
        ]),
        "moonshine-base-en" => Some(vec![
            (
                "preprocess.onnx",
                format!("{MOONSHINE_BASE_EN_BASE_URL}/preprocess.onnx"),
                10_000_000,
                14_077_290,
            ),
            (
                "encode.int8.onnx",
                format!("{MOONSHINE_BASE_EN_BASE_URL}/encode.int8.onnx"),
                40_000_000,
                50_311_494,
            ),
            (
                "uncached_decode.int8.onnx",
                format!("{MOONSHINE_BASE_EN_BASE_URL}/uncached_decode.int8.onnx"),
                100_000_000,
                122_120_451,
            ),
            (
                "cached_decode.int8.onnx",
                format!("{MOONSHINE_BASE_EN_BASE_URL}/cached_decode.int8.onnx"),
                80_000_000,
                99_983_837,
            ),
            (
                "tokens.txt",
                format!("{MOONSHINE_BASE_EN_BASE_URL}/tokens.txt"),
                100_000,
                436_688,
            ),
        ]),
        _ => None,
    }
}

/// Recursively locates `whisper-server.exe` inside `<appDataDir>/models/whisper-bin`.
pub fn find_whisper_server_exe() -> Option<PathBuf> {
    let root = settings::whisper_bin_dir();
    find_exe_recursive(&root, "whisper-server.exe", 3)
}

/// Recursively locates `sherpa-onnx-offline-websocket-server.exe` inside `<appDataDir>/models/sherpa-bin`.
pub fn find_sherpa_server_exe() -> Option<PathBuf> {
    let root = settings::sherpa_bin_dir();
    find_exe_recursive(&root, "sherpa-onnx-offline-websocket-server.exe", 4)
}

fn find_exe_recursive(dir: &Path, target_name: &str, depth: usize) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                if name.eq_ignore_ascii_case(target_name) {
                    return Some(p);
                }
            }
        } else if p.is_dir() && depth > 0 {
            subdirs.push(p);
        }
    }
    for sub in subdirs {
        if let Some(found) = find_exe_recursive(&sub, target_name, depth - 1) {
            return Some(found);
        }
    }
    None
}

/// Returns true if the model's weight files exist on disk (even if runtime isn't downloaded yet).
pub fn are_model_files_present(model_id: &str) -> bool {
    let Some(spec) = find_model_spec(model_id) else {
        return false;
    };
    match spec.runtime {
        SpeechRuntimeKind::WhisperCpp => settings::whisper_model_path(spec.id).exists(),
        SpeechRuntimeKind::SherpaOnnx => {
            let dir = settings::sherpa_model_dir(spec.id);
            let Some(files) = sherpa_model_files(spec.id) else {
                return false;
            };
            files.iter().all(|(name, _, _, _)| dir.join(name).exists())
        }
    }
}

/// Returns true if BOTH the model weights AND its runtime executable are installed.
pub fn is_model_installed(model_id: &str) -> bool {
    let Some(spec) = find_model_spec(model_id) else {
        return false;
    };
    let runtime_ok = match spec.runtime {
        SpeechRuntimeKind::WhisperCpp => find_whisper_server_exe().is_some(),
        SpeechRuntimeKind::SherpaOnnx => find_sherpa_server_exe().is_some(),
    };
    runtime_ok && are_model_files_present(spec.id)
}

pub fn installed_speech_models() -> Vec<String> {
    let whisper_ok = find_whisper_server_exe().is_some();
    let sherpa_ok = find_sherpa_server_exe().is_some();
    SPEECH_MODELS
        .iter()
        .filter(|m| {
            let rt_ok = match m.runtime {
                SpeechRuntimeKind::WhisperCpp => whisper_ok,
                SpeechRuntimeKind::SherpaOnnx => sherpa_ok,
            };
            rt_ok && are_model_files_present(m.id)
        })
        .map(|m| m.id.to_string())
        .collect()
}

pub fn model_disk_path(model_id: &str) -> PathBuf {
    let Some(spec) = find_model_spec(model_id) else {
        return settings::whisper_model_path(model_id);
    };
    match spec.runtime {
        SpeechRuntimeKind::WhisperCpp => settings::whisper_model_path(spec.id),
        SpeechRuntimeKind::SherpaOnnx => settings::sherpa_model_dir(spec.id),
    }
}

pub fn dir_size_bytes(path: &Path) -> u64 {
    if !path.exists() {
        return 0;
    }
    if path.is_file() {
        return fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    }
    let mut total = 0u64;
    if let Ok(entries) = fs::read_dir(path) {
        for e in entries.flatten() {
            total += dir_size_bytes(&e.path());
        }
    }
    total
}

pub fn delete_whisper_runtime() -> Result<(), String> {
    let dir = settings::whisper_bin_dir();
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("Failed to delete Whisper runtime: {e}"))?;
        let _ = fs::create_dir_all(&dir);
    }
    Ok(())
}

pub fn delete_sherpa_runtime() -> Result<(), String> {
    let dir = settings::sherpa_bin_dir();
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .map_err(|e| format!("Failed to delete Sherpa-ONNX runtime: {e}"))?;
        let _ = fs::create_dir_all(&dir);
    }
    Ok(())
}

pub fn delete_speech_model(model_id: &str) -> Result<(), String> {
    let Some(spec) = find_model_spec(model_id) else {
        let p = settings::whisper_model_path(model_id);
        if p.exists() {
            fs::remove_file(&p).map_err(|e| format!("Failed to delete speech model: {e}"))?;
        }
        return Ok(());
    };
    match spec.runtime {
        SpeechRuntimeKind::WhisperCpp => {
            let p = settings::whisper_model_path(spec.id);
            if p.exists() {
                fs::remove_file(&p).map_err(|e| format!("Failed to delete Whisper model: {e}"))?;
            }
        }
        SpeechRuntimeKind::SherpaOnnx => {
            let dir = settings::sherpa_model_dir(spec.id);
            if dir.exists() {
                fs::remove_dir_all(&dir)
                    .map_err(|e| format!("Failed to delete Sherpa-ONNX model: {e}"))?;
            }
        }
    }
    Ok(())
}

enum EngineTransport {
    WhisperHttp { port: u16 },
    SherpaWs { port: u16, input_gain: f32 },
}

/// Persistent local offline speech recognition server (Sherpa-ONNX or accelerated Whisper.cpp).
pub struct OfflineSpeechEngine {
    pub model_id: String,
    pub backend_label: String,
    transport: EngineTransport,
    child: Mutex<Child>,
}

impl OfflineSpeechEngine {
    pub fn load(model_id: &str) -> Result<Self, String> {
        let spec = find_model_spec(model_id)
            .ok_or_else(|| format!("Unknown speech model '{model_id}'."))?;
        match spec.runtime {
            SpeechRuntimeKind::SherpaOnnx => Self::load_sherpa(spec),
            SpeechRuntimeKind::WhisperCpp => Self::load_whisper(spec),
        }
    }

    fn load_whisper(spec: &'static SpeechModelSpec) -> Result<Self, String> {
        let model_path = settings::whisper_model_path(spec.id);
        if !model_path.exists() {
            return Err(format!("{} not downloaded yet.", spec.name));
        }
        let server_exe = find_whisper_server_exe()
            .ok_or_else(|| "Whisper runtime (whisper-server.exe) not installed yet.".to_string())?;

        // Fast optimized flags first (-ac 384 cuts 30s encoder window down ~4x, greedy -bs 1 -bo 1 -nt)
        if let Ok(eng) = Self::spawn_whisper_server(&server_exe, &model_path, spec.id, false, true)
        {
            return Ok(eng);
        }
        if let Ok(eng) = Self::spawn_whisper_server(&server_exe, &model_path, spec.id, true, true) {
            return Ok(eng);
        }
        Self::spawn_whisper_server(&server_exe, &model_path, spec.id, true, false)
    }

    fn spawn_whisper_server(
        server_exe: &Path,
        model_path: &Path,
        model_id: &str,
        force_cpu: bool,
        fast_flags: bool,
    ) -> Result<Self, String> {
        let port = allocate_local_port()?;
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let threads = ((cores * 3) / 4).clamp(2, 8).min(cores);

        let mut cmd = ffmpeg::cmd_hidden(server_exe.to_string_lossy().as_ref());
        if let Some(parent) = server_exe.parent() {
            cmd.current_dir(parent);
        }
        cmd.args([
            "-m",
            model_path.to_string_lossy().as_ref(),
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "-t",
            &threads.to_string(),
        ]);
        if fast_flags {
            cmd.args(["-ac", "384", "-bs", "1", "-bo", "1", "-nt"]);
        }
        if force_cpu {
            cmd.arg("--no-gpu");
        }
        let stderr_log = settings::app_data_dir().join("whisper-stderr.log");
        cmd.stdin(Stdio::null()).stdout(Stdio::null());
        if let Ok(f) = fs::File::create(&stderr_log) {
            cmd.stderr(Stdio::from(f));
        } else {
            cmd.stderr(Stdio::null());
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start whisper-server.exe: {e}"))?;

        wait_for_port_ready(
            &mut child,
            port,
            Duration::from_secs(20),
            "Whisper",
            Some(&stderr_log),
        )?;

        let backend_label = if force_cpu {
            format!("Whisper Fast · CPU ({threads}T)")
        } else {
            format!("Whisper Fast · {threads}T")
        };

        Ok(Self {
            model_id: model_id.to_string(),
            backend_label,
            transport: EngineTransport::WhisperHttp { port },
            child: Mutex::new(child),
        })
    }

    fn load_sherpa(spec: &'static SpeechModelSpec) -> Result<Self, String> {
        let model_dir = settings::sherpa_model_dir(spec.id);
        if !are_model_files_present(spec.id) {
            return Err(format!("{} not downloaded yet.", spec.name));
        }
        let server_exe = find_sherpa_server_exe().ok_or_else(|| {
            "Sherpa-ONNX runtime (sherpa-onnx-offline-websocket-server.exe) not installed yet."
                .to_string()
        })?;

        let port = allocate_local_port()?;
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let threads = (cores / 2).clamp(2, 6).min(cores);

        let mut cmd = ffmpeg::cmd_hidden(server_exe.to_string_lossy().as_ref());
        if let Some(parent) = server_exe.parent() {
            cmd.current_dir(parent);
        }

        let tokens = model_dir.join("tokens.txt");
        let access_log = settings::app_data_dir().join("sherpa-access.log");
        // Note: sherpa-onnx v2.0.4 offline websocket server does NOT accept --host; it binds --port directly.
        cmd.arg(format!("--port={port}"))
            .arg("--num-io-threads=1")
            .arg("--num-work-threads=1")
            .arg(format!("--num-threads={threads}"))
            .arg(format!("--log-file={}", access_log.to_string_lossy()))
            .arg(format!("--tokens={}", tokens.to_string_lossy()));

        let input_gain = match spec.id {
            "moonshine-tiny-en" | "moonshine-base-en" => {
                cmd.arg(format!(
                    "--moonshine-preprocessor={}",
                    model_dir.join("preprocess.onnx").to_string_lossy()
                ))
                .arg(format!(
                    "--moonshine-encoder={}",
                    model_dir.join("encode.int8.onnx").to_string_lossy()
                ))
                .arg(format!(
                    "--moonshine-uncached-decoder={}",
                    model_dir.join("uncached_decode.int8.onnx").to_string_lossy()
                ))
                .arg(format!(
                    "--moonshine-cached-decoder={}",
                    model_dir.join("cached_decode.int8.onnx").to_string_lossy()
                ));
                1.0f32
            }
            other => return Err(format!("Unsupported Sherpa-ONNX model: {other}")),
        };

        let stderr_log = settings::app_data_dir().join("sherpa-stderr.log");
        cmd.stdin(Stdio::null()).stdout(Stdio::null());
        if let Ok(f) = fs::File::create(&stderr_log) {
            cmd.stderr(Stdio::from(f));
        } else {
            cmd.stderr(Stdio::null());
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to start Sherpa-ONNX server: {e}"))?;

        wait_for_port_ready(
            &mut child,
            port,
            Duration::from_secs(20),
            "Sherpa-ONNX",
            Some(&stderr_log),
        )?;

        let backend_label = format!("Sherpa-ONNX · Fast ({threads}T)");

        Ok(Self {
            model_id: spec.id.to_string(),
            backend_label,
            transport: EngineTransport::SherpaWs { port, input_gain },
            child: Mutex::new(child),
        })
    }

    /// Transcribe 16 kHz mono float32 speech locally via the active offline engine.
    pub fn transcribe(
        &self,
        samples_16k: &[f32],
        language: &str,
        phrases_hint: &[String],
    ) -> Result<String, String> {
        if samples_16k.is_empty() {
            return Ok(String::new());
        }

        // Trim leading/trailing dead silence (keeping 220ms padding on each side) for huge speed boost
        let trimmed = trim_speech_silence(samples_16k);
        if trimmed.len() < 1_600 {
            return Ok(String::new());
        }

        match self.transport {
            EngineTransport::WhisperHttp { port } => {
                self.transcribe_whisper(port, trimmed, language, phrases_hint)
            }
            EngineTransport::SherpaWs { port, input_gain } => {
                self.transcribe_sherpa(port, trimmed, input_gain)
            }
        }
    }

    fn transcribe_whisper(
        &self,
        port: u16,
        samples_16k: &[f32],
        language: &str,
        phrases_hint: &[String],
    ) -> Result<String, String> {
        let max_abs = samples_16k.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
        let gain = if max_abs > 0.004 {
            (0.88 / max_abs).min(16.0)
        } else {
            1.0
        };
        let wav_bytes = encode_wav_16k_mono(samples_16k, gain);

        let prompt_hint = if phrases_hint.is_empty() {
            "PeakFrame, clip that.".to_string()
        } else {
            format!("{}.", phrases_hint.join(". "))
        };
        let lang = match self.model_id.as_str() {
            "whisper-base-en" | "whisper-small-en" => "en",
            _ => match language {
                "tr" | "en" | "auto" => language,
                _ => "auto",
            },
        };

        let boundary = "----PeakFrameWhisperBoundary7MA4YWxkTrZu0gW";
        let mut body = Vec::with_capacity(wav_bytes.len() + 1024);

        let push_field = |buf: &mut Vec<u8>, name: &str, value: &str| {
            buf.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
                )
                .as_bytes(),
            );
        };

        push_field(&mut body, "temperature", "0.0");
        push_field(&mut body, "temperature_inc", "0.0");
        push_field(&mut body, "beam_size", "1");
        push_field(&mut body, "best_of", "1");
        push_field(&mut body, "audio_ctx", "384");
        push_field(&mut body, "no_timestamps", "true");
        push_field(&mut body, "response_format", "json");
        push_field(&mut body, "language", lang);
        push_field(&mut body, "prompt", &prompt_hint);

        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&wav_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let addr = format!("127.0.0.1:{port}");
        let mut stream =
            TcpStream::connect_timeout(&addr.parse().unwrap(), Duration::from_secs(2))
                .map_err(|e| format!("Whisper connection failed: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(12)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        let header = format!(
            "POST /inference HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Content-Type: multipart/form-data; boundary={boundary}\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\r\n",
            body.len()
        );
        stream
            .write_all(header.as_bytes())
            .and_then(|_| stream.write_all(&body))
            .and_then(|_| stream.flush())
            .map_err(|e| format!("Whisper request failed: {e}"))?;

        let mut resp = Vec::new();
        stream
            .read_to_end(&mut resp)
            .map_err(|e| format!("Whisper response read failed: {e}"))?;

        let raw = String::from_utf8_lossy(&resp);
        let (_, resp_body) = raw
            .split_once("\r\n\r\n")
            .ok_or_else(|| "Invalid HTTP response from Whisper".to_string())?;

        let json_str = extract_json_object(resp_body);
        let parsed: serde_json::Value = serde_json::from_str(json_str)
            .map_err(|e| format!("Whisper JSON parse failed: {e}"))?;
        let raw_text = parsed
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        Ok(clean_transcript(raw_text))
    }

    fn transcribe_sherpa(
        &self,
        port: u16,
        samples_16k: &[f32],
        input_gain: f32,
    ) -> Result<String, String> {
        // Normalize quiet mics to normal speech level (~0.75 peak), then apply model-specific input gain
        let max_abs = samples_16k.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
        let norm_gain = if max_abs > 0.004 {
            (0.75 / max_abs).min(14.0)
        } else {
            1.0
        };

        let audio_bytes_len = (samples_16k.len() * 4) as i32;
        let mut payload = Vec::with_capacity(8 + audio_bytes_len as usize);
        payload.extend_from_slice(&16_000i32.to_le_bytes());
        payload.extend_from_slice(&audio_bytes_len.to_le_bytes());
        for &s in samples_16k {
            let normalized = (s * norm_gain).clamp(-1.0, 1.0);
            let scaled = normalized * input_gain;
            payload.extend_from_slice(&scaled.to_le_bytes());
        }

        let raw_json = sherpa_ws_transcribe(port, &payload)?;
        let json_str = extract_json_object(&raw_json);
        let parsed: serde_json::Value = serde_json::from_str(json_str)
            .map_err(|e| format!("Sherpa-ONNX JSON parse failed: {e}"))?;
        let raw_text = parsed
            .get("text")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();

        Ok(clean_transcript(raw_text))
    }
}

impl Drop for OfflineSpeechEngine {
    fn drop(&mut self) {
        let mut child = self.child.lock();
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn allocate_local_port() -> Result<u16, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("Failed to allocate local port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| e.to_string())?
        .port();
    drop(listener);
    Ok(port)
}

fn wait_for_port_ready(
    child: &mut Child,
    port: u16,
    timeout: Duration,
    label: &str,
    stderr_log: Option<&Path>,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    while Instant::now() < deadline {
        if let Ok(Some(exit)) = child.try_wait() {
            let detail = stderr_log
                .and_then(|p| fs::read_to_string(p).ok())
                .and_then(|s| {
                    s.lines()
                        .rev()
                        .find(|l| !l.trim().is_empty())
                        .map(|l| l.trim().to_string())
                });
            return match detail {
                Some(line) => Err(format!("{label} server exited early ({exit}): {line}")),
                None => Err(format!("{label} server exited early ({exit})")),
            };
        }
        if TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(120));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(format!("Timed out waiting for {label} server startup."))
}

/// Minimal RFC 6455 WebSocket client for `sherpa-onnx-offline-websocket-server.exe`.
fn sherpa_ws_transcribe(port: u16, binary_payload: &[u8]) -> Result<String, String> {
    let addr = format!("127.0.0.1:{port}");
    let mut stream = TcpStream::connect_timeout(&addr.parse().unwrap(), Duration::from_secs(2))
        .map_err(|e| format!("Sherpa-ONNX connection failed: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(12)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let req = format!(
        "GET / HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Sherpa-ONNX handshake write failed: {e}"))?;

    // Read HTTP 101 response header up to \r\n\r\n
    let mut hdr_buf = Vec::with_capacity(512);
    let mut byte = [0u8; 1];
    while hdr_buf.len() < 4096 {
        stream
            .read_exact(&mut byte)
            .map_err(|e| format!("Sherpa-ONNX handshake read failed: {e}"))?;
        hdr_buf.push(byte[0]);
        if hdr_buf.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    if !hdr_str.contains("101") {
        return Err(format!(
            "Sherpa-ONNX WebSocket upgrade failed: {}",
            hdr_str.lines().next().unwrap_or("")
        ));
    }

    // Send binary audio payload frame
    ws_write_client_frame(&mut stream, 0x02, binary_payload)
        .map_err(|e| format!("Sherpa-ONNX audio send failed: {e}"))?;

    // Read response text frame (reassembling fragments if needed, answering pings)
    let mut full_msg = Vec::new();
    loop {
        let (fin, opcode, payload) = ws_read_server_frame(&mut stream)
            .map_err(|e| format!("Sherpa-ONNX response read failed: {e}"))?;
        match opcode {
            0x01 | 0x00 => {
                full_msg.extend_from_slice(&payload);
                if fin {
                    break;
                }
            }
            0x09 => {
                // Ping -> Pong
                let _ = ws_write_client_frame(&mut stream, 0x0A, &payload);
            }
            0x08 => break, // Close
            _ => {}
        }
    }

    // Gracefully end session per Sherpa-ONNX protocol
    let _ = ws_write_client_frame(&mut stream, 0x01, b"Done");
    let _ = ws_write_client_frame(&mut stream, 0x08, &[]);

    String::from_utf8(full_msg).map_err(|e| format!("Sherpa-ONNX UTF-8 decode failed: {e}"))
}

fn ws_write_client_frame<W: Write>(
    writer: &mut W,
    opcode: u8,
    payload: &[u8],
) -> std::io::Result<()> {
    let mut header = Vec::with_capacity(14);
    header.push(0x80 | (opcode & 0x0F)); // FIN=1
    let len = payload.len();
    if len < 126 {
        header.push(0x80 | (len as u8)); // MASK=1
    } else if len <= 65_535 {
        header.push(0x80 | 126);
        header.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        header.push(0x80 | 127);
        header.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = [0x37u8, 0xFA, 0x21, 0x3D];
    header.extend_from_slice(&mask);
    writer.write_all(&header)?;

    let mut masked = Vec::with_capacity(len);
    for (i, &b) in payload.iter().enumerate() {
        masked.push(b ^ mask[i & 3]);
    }
    writer.write_all(&masked)?;
    writer.flush()
}

fn ws_read_server_frame<R: Read>(reader: &mut R) -> std::io::Result<(bool, u8, Vec<u8>)> {
    let mut head = [0u8; 2];
    reader.read_exact(&mut head)?;
    let fin = (head[0] & 0x80) != 0;
    let opcode = head[0] & 0x0F;
    let masked = (head[1] & 0x80) != 0;
    let mut len = (head[1] & 0x7F) as u64;
    if len == 126 {
        let mut ext = [0u8; 2];
        reader.read_exact(&mut ext)?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        reader.read_exact(&mut ext)?;
        len = u64::from_be_bytes(ext);
    }
    if len > 4 * 1024 * 1024 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "WebSocket frame too large",
        ));
    }
    let mut mask = [0u8; 4];
    if masked {
        reader.read_exact(&mut mask)?;
    }
    let mut payload = vec![0u8; len as usize];
    if len > 0 {
        reader.read_exact(&mut payload)?;
    }
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
    }
    Ok((fin, opcode, payload))
}

/// Trims leading and trailing silence from 16 kHz audio, keeping ~220ms padding on each side.
/// Dramatically accelerates variable-length models (Moonshine, FastConformer) and avoids hallucinations.
pub fn trim_speech_silence(samples_16k: &[f32]) -> &[f32] {
    const FRAME: usize = 320; // 20ms @ 16kHz
    const PAD_SAMPLES: usize = 3_520; // 220ms padding on each side
    if samples_16k.len() <= FRAME * 4 {
        return samples_16k;
    }
    let max_abs = samples_16k.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    if max_abs < 0.0025 {
        return &[];
    }
    // Dynamic noise-gate threshold: at least 0.004 and at least 6% of peak amplitude
    let threshold = (max_abs * 0.06).max(0.004);
    let mut first_active: Option<usize> = None;
    let mut last_active: usize = 0;

    for (idx, chunk) in samples_16k.chunks(FRAME).enumerate() {
        let rms = (chunk.iter().map(|&x| x * x).sum::<f32>() / chunk.len() as f32).sqrt();
        if rms >= threshold {
            let start = idx * FRAME;
            if first_active.is_none() {
                first_active = Some(start);
            }
            last_active = (start + chunk.len()).min(samples_16k.len());
        }
    }

    let Some(first) = first_active else {
        return &[];
    };
    let start = first.saturating_sub(PAD_SAMPLES);
    let end = (last_active + PAD_SAMPLES).min(samples_16k.len());
    if end <= start {
        return &[];
    }
    &samples_16k[start..end]
}

fn extract_json_object(body: &str) -> &str {
    if let (Some(start), Some(end)) = (body.find('{'), body.rfind('}')) {
        if end >= start {
            return &body[start..=end];
        }
    }
    body.trim()
}

/// Strips silence/hallucination artifacts (e.g. `[BLANK_AUDIO]`, `(müzik)`, subtitle hallucinations).
fn clean_transcript(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut in_brackets = false;
    let mut in_parens = false;
    for ch in raw.chars() {
        match ch {
            '[' => in_brackets = true,
            ']' => in_brackets = false,
            '(' => in_parens = true,
            ')' => in_parens = false,
            _ if !in_brackets && !in_parens => cleaned.push(ch),
            _ => {}
        }
    }
    let collapsed = cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string();

    let low = normalize_phrase(&collapsed);
    const HALLUCINATIONS: &[&str] = &[
        "altyazi",
        "izlediginiz icin tesekkurler",
        "abone olmayi unutmayin",
        "tesekkur ederim",
        "thank you for watching",
        "thanks for watching",
        "subtitles by",
        "blank audio",
        "muzik",
    ];
    if HALLUCINATIONS.iter().any(|h| low == *h) {
        return String::new();
    }
    collapsed
}

fn encode_wav_16k_mono(samples: &[f32], gain: f32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        let v = (s * gain).clamp(-1.0, 1.0);
        let i = (v * i16::MAX as f32) as i16;
        wav.extend_from_slice(&i.to_le_bytes());
    }
    wav
}

/// Downloads prebuilt Windows x64 `whisper.cpp` runtime (`whisper-server.exe` + DLLs) if not yet installed.
pub fn ensure_whisper_runtime_installed() -> Result<PathBuf, String> {
    ensure_whisper_runtime_installed_with_progress(|_, _, _| {})
}

pub fn ensure_whisper_runtime_installed_with_progress<F>(mut on_progress: F) -> Result<PathBuf, String>
where
    F: FnMut(&str, u64, u64),
{
    if let Some(existing) = find_whisper_server_exe() {
        return Ok(existing);
    }

    let bin_dir = settings::whisper_bin_dir();
    let zip_path = bin_dir.join("whisper-bin.zip");
    let zip_url = resolve_whisper_zip_url().unwrap_or_else(|| WHISPER_FALLBACK_ZIP.to_string());
    let expected = 9_500_000u64;

    download_file_curl_with_progress(
        &zip_url,
        &zip_path,
        2_000_000,
        240,
        "Whisper runtime",
        |downloaded| on_progress("downloading_runtime", downloaded.min(expected), expected),
    )?;

    on_progress("extracting", expected, expected);
    let extract_cmd = format!(
        "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
        zip_path.to_string_lossy().replace('\'', "''"),
        bin_dir.to_string_lossy().replace('\'', "''")
    );
    let ex_out = ffmpeg::cmd_hidden("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &extract_cmd])
        .output()
        .map_err(|e| format!("Failed to extract Whisper runtime: {e}"))?;
    let _ = fs::remove_file(&zip_path);

    if !ex_out.status.success() {
        let stderr = String::from_utf8_lossy(&ex_out.stderr);
        return Err(format!("Whisper runtime extraction failed: {}", stderr.trim()));
    }

    find_whisper_server_exe()
        .ok_or_else(|| "whisper-server.exe was not found inside downloaded archive.".to_string())
}

/// Downloads prebuilt Windows x64 `sherpa-onnx` runtime (`sherpa-onnx-offline-websocket-server.exe` + ONNXRuntime DLLs).
pub fn ensure_sherpa_runtime_installed() -> Result<PathBuf, String> {
    ensure_sherpa_runtime_installed_with_progress(|_, _, _| {})
}

pub fn ensure_sherpa_runtime_installed_with_progress<F>(mut on_progress: F) -> Result<PathBuf, String>
where
    F: FnMut(&str, u64, u64),
{
    if let Some(existing) = find_sherpa_server_exe() {
        return Ok(existing);
    }

    let bin_dir = settings::sherpa_bin_dir();
    let archive_path = bin_dir.join("sherpa-onnx-win-x64.tar.bz2");
    let expected = 32_501_581u64;

    download_file_curl_with_progress(
        SHERPA_RUNTIME_URL,
        &archive_path,
        15_000_000,
        360,
        "Sherpa-ONNX runtime",
        |downloaded| on_progress("downloading_runtime", downloaded.min(expected), expected),
    )?;

    on_progress("extracting", expected, expected);
    // Windows 10/11 includes bsdtar (tar.exe) with native bzip2 support
    let ex_out = ffmpeg::cmd_hidden("tar.exe")
        .args(["-xjf"])
        .arg(&archive_path)
        .arg("-C")
        .arg(&bin_dir)
        .output()
        .map_err(|e| format!("Failed to invoke tar.exe to extract Sherpa-ONNX runtime: {e}"))?;
    let _ = fs::remove_file(&archive_path);

    if !ex_out.status.success() {
        let stderr = String::from_utf8_lossy(&ex_out.stderr);
        return Err(format!(
            "Sherpa-ONNX runtime extraction failed: {}",
            stderr.trim()
        ));
    }

    find_sherpa_server_exe().ok_or_else(|| {
        "sherpa-onnx-offline-websocket-server.exe was not found inside downloaded archive."
            .to_string()
    })
}

pub fn ensure_runtime_for_model(model_id: &str) -> Result<(), String> {
    let spec = find_model_spec(model_id)
        .ok_or_else(|| format!("Unknown speech model '{model_id}'."))?;
    match spec.runtime {
        SpeechRuntimeKind::SherpaOnnx => {
            ensure_sherpa_runtime_installed()?;
        }
        SpeechRuntimeKind::WhisperCpp => {
            ensure_whisper_runtime_installed()?;
        }
    }
    Ok(())
}

pub fn download_file_curl_with_progress<F>(
    url: &str,
    dst: &Path,
    min_bytes: u64,
    max_time_secs: u32,
    label: &str,
    mut on_bytes: F,
) -> Result<(), String>
where
    F: FnMut(u64),
{
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = dst.with_extension("part");
    let _ = fs::remove_file(&tmp);

    let mut child = ffmpeg::cmd_hidden("curl.exe")
        .args([
            "-fsSL",
            "--retry",
            "2",
            "--max-time",
            &max_time_secs.to_string(),
            "-H",
            "User-Agent: PeakFrame-Desktop",
            "-o",
        ])
        .arg(&tmp)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to invoke curl.exe for {label}: {e}"))?;

    let mut last_reported = 0u64;
    let status = loop {
        if let Some(s) = child
            .try_wait()
            .map_err(|e| format!("Failed while waiting for {label} download: {e}"))?
        {
            break s;
        }
        if let Ok(meta) = fs::metadata(&tmp) {
            let cur = meta.len();
            if cur != last_reported {
                last_reported = cur;
                on_bytes(cur);
            }
        }
        std::thread::sleep(Duration::from_millis(120));
    };

    let mut stderr_text = String::new();
    if let Some(mut err_pipe) = child.stderr.take() {
        let _ = err_pipe.read_to_string(&mut stderr_text);
    }

    if !status.success() || !tmp.exists() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{label} download failed: {}", stderr_text.trim()));
    }
    let meta = fs::metadata(&tmp).map_err(|e| e.to_string())?;
    if meta.len() < min_bytes {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Downloaded {label} looks incomplete."));
    }
    on_bytes(meta.len());
    fs::rename(&tmp, dst).map_err(|e| format!("Failed to save {label}: {e}"))?;
    Ok(())
}

fn resolve_whisper_zip_url() -> Option<String> {
    let out = ffmpeg::cmd_hidden("curl.exe")
        .args([
            "-fsSL",
            "--max-time",
            "15",
            "-H",
            "User-Agent: PeakFrame-Desktop",
            WHISPER_RELEASES_API,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let releases: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let list = releases.as_array()?;

    for rel in list {
        let Some(assets) = rel.get("assets").and_then(|v| v.as_array()) else {
            continue;
        };
        for a in assets {
            let name = a.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case("whisper-bin-x64.zip") {
                if let Some(url) = a.get("browser_download_url").and_then(|v| v.as_str()) {
                    return Some(url.to_string());
                }
            }
        }
    }
    None
}

/// Downloads the required runtime + selected speech model weights, reporting live byte progress.
pub fn download_speech_model_with_progress<F>(
    model_id: &str,
    mut on_progress: F,
) -> Result<String, String>
where
    F: FnMut(&str, u64, u64),
{
    let spec = find_model_spec(model_id)
        .ok_or_else(|| format!("Unknown speech model '{model_id}'."))?;

    match spec.runtime {
        SpeechRuntimeKind::WhisperCpp => {
            let (url, min_bytes, model_expected) = whisper_download_info(spec.id)
                .ok_or_else(|| format!("No download URL for {}", spec.id))?;
            let needs_runtime = find_whisper_server_exe().is_none();
            let runtime_expected = if needs_runtime { 9_500_000u64 } else { 0 };
            let total_expected = runtime_expected + model_expected;

            if needs_runtime {
                ensure_whisper_runtime_installed_with_progress(|stage, dl, _| {
                    on_progress(stage, dl.min(runtime_expected), total_expected);
                })?;
            }

            let dst = settings::whisper_model_path(spec.id);
            if dst.exists() {
                on_progress("downloading", total_expected, total_expected);
                return Ok(dst.to_string_lossy().to_string());
            }
            on_progress("downloading", runtime_expected, total_expected);
            download_file_curl_with_progress(url, &dst, min_bytes, 900, spec.name, |dl| {
                on_progress(
                    "downloading",
                    (runtime_expected + dl).min(total_expected),
                    total_expected,
                );
            })?;
            Ok(dst.to_string_lossy().to_string())
        }
        SpeechRuntimeKind::SherpaOnnx => {
            let files = sherpa_model_files(spec.id)
                .ok_or_else(|| format!("No download files for {}", spec.id))?;
            let needs_runtime = find_sherpa_server_exe().is_none();
            let runtime_expected = if needs_runtime { 32_501_581u64 } else { 0 };
            let model_expected: u64 = files.iter().map(|(_, _, _, exp)| *exp).sum();
            let total_expected = runtime_expected + model_expected;

            if needs_runtime {
                ensure_sherpa_runtime_installed_with_progress(|stage, dl, _| {
                    on_progress(stage, dl.min(runtime_expected), total_expected);
                })?;
            }

            let dir = settings::sherpa_model_dir(spec.id);
            let _ = fs::create_dir_all(&dir);
            let mut completed_bytes = runtime_expected;
            on_progress("downloading", completed_bytes, total_expected);

            for (filename, url, min_bytes, file_expected) in files {
                let dst = dir.join(filename);
                if dst.exists()
                    && fs::metadata(&dst)
                        .map(|m| m.len() >= min_bytes)
                        .unwrap_or(false)
                {
                    completed_bytes += file_expected;
                    on_progress(
                        "downloading",
                        completed_bytes.min(total_expected),
                        total_expected,
                    );
                    continue;
                }
                let label = format!("{} ({filename})", spec.name);
                download_file_curl_with_progress(&url, &dst, min_bytes, 900, &label, |dl| {
                    on_progress(
                        "downloading",
                        (completed_bytes + dl.min(file_expected)).min(total_expected),
                        total_expected,
                    );
                })?;
                completed_bytes += file_expected;
            }
            Ok(dir.to_string_lossy().to_string())
        }
    }
}

/// Checks if a transcribed Turkish or English utterance matches any configured wake-word phrase.
/// Strictly requires BOTH a wake-word match AND the command words so normal chat won't false-trigger.
pub fn match_voice_command(transcript: &str, configured_phrases: &[String]) -> Option<String> {
    let norm_t = normalize_phrase(transcript);
    if norm_t.len() < 4 {
        return None;
    }
    let compact_t = norm_t.replace(' ', "");

    for phrase in configured_phrases {
        let norm_p = normalize_phrase(phrase);
        if norm_p.is_empty() {
            continue;
        }
        let compact_p = norm_p.replace(' ', "");

        if norm_t.contains(&norm_p) || compact_t.contains(&compact_p) {
            return Some(phrase.clone());
        }

        let words: Vec<&str> = norm_p.split_whitespace().collect();
        if words.len() >= 2 {
            let wake_has_peakframe = words[0].contains("peak")
                || words[0].contains("frame")
                || words[0].contains("pik");
            let wake_matched = if wake_has_peakframe {
                has_peakframe_wake_word(&norm_t, &compact_t)
            } else {
                fuzzy_contains_token(&norm_t, words[0], 0.72)
            };
            if !wake_matched {
                continue;
            }

            let action_phrase = words[1..].join(" ");
            let action_compact = words[1..].join("");
            if fuzzy_contains_token(&norm_t, &action_phrase, 0.70)
                || fuzzy_contains_token(&compact_t, &action_compact, 0.70)
                || ((action_phrase.contains("clip") || action_phrase.contains("klip"))
                    && (norm_t.contains("clip")
                        || norm_t.contains("klip")
                        || norm_t.contains("klib")
                        || norm_t.contains("kilip")
                        || norm_t.contains("kesit")
                        || norm_t.contains("click that")))
                || (action_phrase.contains("save")
                    && (norm_t.contains("save") || norm_t.contains("safe that")))
                || (action_phrase.contains("kaydet")
                    && (norm_t.contains("kaydet")
                        || norm_t.contains("kayit")
                        || fuzzy_contains_token(&compact_t, "kaydet", 0.70)))
            {
                return Some(phrase.clone());
            }
        } else if words.len() == 1 && words[0].len() >= 4 {
            if fuzzy_contains_token(&norm_t, words[0], 0.76)
                || fuzzy_contains_token(&compact_t, words[0], 0.76)
            {
                return Some(phrase.clone());
            }
        }
    }
    None
}

fn has_peakframe_wake_word(norm_t: &str, compact_t: &str) -> bool {
    const WAKE_VARIANTS: &[&str] = &[
        "peakframe",
        "peak frame",
        "peek frame",
        "pik frame",
        "pik freym",
        "pik frem",
        "pikfrem",
        "pikfereym",
        "pik firim",
        "pik ferim",
        "pik firem",
        "pik fireym",
        "pik reym",
        "bik freym",
        "bik frem",
        "pek freym",
        "pek frem",
        "big frame",
        "big freym",
        "pick frame",
        "peak frem",
        "peak from",
        "peakfriend",
    ];
    for v in WAKE_VARIANTS {
        if norm_t.contains(v) || compact_t.contains(&v.replace(' ', "")) {
            return true;
        }
    }
    fuzzy_contains_token(compact_t, "peakframe", 0.68)
        || fuzzy_contains_token(compact_t, "pikfreym", 0.70)
        || fuzzy_contains_token(compact_t, "pikfrem", 0.72)
}

pub fn normalize_phrase(s: &str) -> String {
    // Replace Turkish capital dotted 'İ' before to_lowercase() so Unicode doesn't emit combining U+0307
    let pre = s.replace('İ', "i").replace('I', "i");
    let mapped: String = pre
        .to_lowercase()
        .chars()
        .filter(|&c| c != '\u{0307}')
        .map(|c| match c {
            'ı' | 'i' => 'i',
            'ğ' => 'g',
            'ü' => 'u',
            'ş' => 's',
            'ö' => 'o',
            'ç' => 'c',
            'a'..='z' | '0'..='9' => c,
            _ => ' ',
        })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fuzzy_contains_token(haystack: &str, needle: &str, min_sim: f32) -> bool {
    let h: Vec<char> = haystack.chars().collect();
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() || h.len() + 2 < n.len() {
        return false;
    }
    let min_win = n.len().saturating_sub(2).max(1);
    let max_win = (n.len() + 2).min(h.len());
    for win in min_win..=max_win {
        for start in 0..=h.len().saturating_sub(win) {
            let sub = &h[start..start + win];
            let dist = levenshtein(sub, &n);
            let denom = sub.len().max(n.len()) as f32;
            let sim = 1.0 - (dist as f32 / denom);
            if sim >= min_sim {
                return true;
            }
        }
    }
    false
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_command_understands_turkish_and_english_with_wake_word() {
        let phrases = vec![
            "PeakFrame, klip al".to_string(),
            "PeakFrame kaydet".to_string(),
            "PeakFrame, clip that".to_string(),
        ];
        assert!(match_voice_command("PeakFrame klip al", &phrases).is_some());
        assert!(match_voice_command("Pik freym bunu kaydet!", &phrases).is_some());
        assert!(match_voice_command("Pik frem klibi al", &phrases).is_some());
        assert!(match_voice_command("PeakFrame, klibi kaydet lütfen", &phrases).is_some());
        assert!(match_voice_command("hey peak frame clip that right now", &phrases).is_some());
        // Must NOT trigger without wake word!
        assert!(match_voice_command("kanka bunu klip al efsane goldü", &phrases).is_none());
        assert!(match_voice_command("yo bro clip that insane shot", &phrases).is_none());
    }

    #[test]
    fn cleans_hallucinations_and_trims_silence() {
        assert_eq!(clean_transcript("[BLANK_AUDIO]"), "");
        assert_eq!(clean_transcript("(müzik) PeakFrame klip al"), "PeakFrame klip al");
        assert_eq!(clean_transcript("İzlediğiniz için teşekkürler"), "");

        let wav = encode_wav_16k_mono(&[0.0, 0.5, -0.5, 0.25], 1.0);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(wav.len(), 44 + 8);

        // 1s silence + 0.5s speech + 1s silence -> trimmed keeps ~0.5s + padding
        let mut buf = vec![0.0f32; 40_000];
        for s in &mut buf[16_000..24_000] {
            *s = 0.4;
        }
        let trimmed = trim_speech_silence(&buf);
        assert!(trimmed.len() >= 8_000 && trimmed.len() <= 16_000);
    }

    #[test]
    fn websocket_client_roundtrips_with_mock_sherpa_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req_buf = [0u8; 1024];
            let n = sock.read(&mut req_buf).unwrap();
            assert!(String::from_utf8_lossy(&req_buf[..n]).contains("Upgrade: websocket"));
            sock.write_all(
                b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n",
            )
            .unwrap();

            // Read client masked binary frame
            let (fin, opcode, payload) = ws_read_server_frame(&mut sock).unwrap();
            assert!(fin);
            assert_eq!(opcode, 0x02);
            assert_eq!(i32::from_le_bytes(payload[0..4].try_into().unwrap()), 16_000);

            // Send unmasked server text frame
            let resp = br#"{"text": "PeakFrame klip al"}"#;
            let mut frame = vec![0x81u8, resp.len() as u8];
            frame.extend_from_slice(resp);
            sock.write_all(&frame).unwrap();
            sock.flush().unwrap();
        });

        let mut payload = Vec::new();
        payload.extend_from_slice(&16_000i32.to_le_bytes());
        payload.extend_from_slice(&16i32.to_le_bytes());
        payload.extend_from_slice(&[0u8; 16]);

        let json = sherpa_ws_transcribe(port, &payload).unwrap();
        server.join().unwrap();
        assert!(json.contains("PeakFrame klip al"));
    }

    #[test]
    fn model_catalog_prioritizes_moonshine_base_and_excludes_removed_models() {
        assert_eq!(SPEECH_MODELS[0].id, "moonshine-base-en");
        assert!(SPEECH_MODELS[0].recommended);
        assert_eq!(SPEECH_MODELS[1].id, "whisper-small");
        assert!(SPEECH_MODELS[1].recommended);
        for removed in ["ufakzeka-kulak-tr", "whisper-tiny-en", "whisper-medium-en"] {
            assert!(!is_valid_model_id(removed));
        }
    }

    #[test]
    fn sherpa_moonshine_loads_and_transcribes_if_installed() {
        if !is_model_installed("moonshine-tiny-en") {
            return;
        }
        let eng = OfflineSpeechEngine::load("moonshine-tiny-en")
            .expect("Sherpa-ONNX moonshine-tiny-en should load cleanly");
        // Send 1.0s synthetic tone so trim_speech_silence keeps it and Sherpa-ONNX runs full WS roundtrip
        let samples: Vec<f32> = (0..16_000)
            .map(|i| (i as f32 * 0.08).sin() * 0.25)
            .collect();
        let res = eng.transcribe(&samples, "en", &[]);
        assert!(res.is_ok(), "Sherpa-ONNX transcribe failed: {:?}", res.err());
    }
}

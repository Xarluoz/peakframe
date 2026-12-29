use crate::models::AudioDeviceInfo;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};

pub const TARGET_SAMPLE_RATE: u32 = 48_000;
pub const TARGET_CHANNELS: usize = 2;
const MAX_STAGING_SAMPLES: usize = (TARGET_SAMPLE_RATE as usize * TARGET_CHANNELS) / 6; // ~166ms cap

/// RAII guard for Windows 1ms multimedia timer resolution while audio pacing is active.
struct HighResTimerGuard;

impl HighResTimerGuard {
    fn acquire() -> Self {
        #[cfg(target_os = "windows")]
        unsafe {
            timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            timeEndPeriod(1);
        }
    }
}

pub fn list_input_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let Ok(devices) = host.input_devices() else {
        return vec![];
    };
    devices
        .filter_map(|d| d.name().ok())
        .map(|name| AudioDeviceInfo {
            is_default: default_name.as_deref() == Some(name.as_str()),
            name,
            kind: "input".to_string(),
        })
        .collect()
}

pub fn list_output_devices() -> Vec<AudioDeviceInfo> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());
    let Ok(devices) = host.output_devices() else {
        return vec![];
    };
    devices
        .filter_map(|d| d.name().ok())
        .map(|name| AudioDeviceInfo {
            is_default: default_name.as_deref() == Some(name.as_str()),
            name,
            kind: "output".to_string(),
        })
        .collect()
}

struct StagingQueue {
    samples: VecDeque<i16>,
}

impl StagingQueue {
    fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(4800 * TARGET_CHANNELS),
        }
    }

    fn push(&mut self, data: &[i16]) {
        for &s in data {
            self.samples.push_back(s);
        }
        if self.samples.len() > MAX_STAGING_SAMPLES {
            let drop_samples = (self.samples.len() - MAX_STAGING_SAMPLES) & !1;
            self.samples.drain(..drop_samples);
        }
    }

    fn pop_frames_padded(&mut self, frames: usize, dst: &mut Vec<i16>) {
        dst.clear();
        let wanted = frames * TARGET_CHANNELS;
        dst.reserve(wanted);
        let avail = self.samples.len().min(wanted);
        for _ in 0..avail {
            dst.push(self.samples.pop_front().unwrap_or(0));
        }
        if avail < wanted {
            dst.resize(wanted, 0);
        }
    }
}

/// Wall-clock-locked continuous 48kHz stereo PCM ring buffer in RAM.
/// Every 10ms, advances exact elapsed frames from `stream_start` (padding silence whenever WASAPI
/// loopback stops during quiet scenes), guaranteeing 0.0ms cumulative A/V drift over hours.
struct RamRingInner {
    stream_start: Instant,
    total_frames_emitted: u64,
    max_frames: usize,
    samples: VecDeque<i16>,  // interleaved stereo 48kHz
    mono_16k: VecDeque<f32>, // rolling 2s 16kHz mono float32 for live mic meter & YAMNet AI
    live_rms_db: f32,
}

impl RamRingInner {
    fn new(stream_start: Instant, max_seconds: u32) -> Self {
        let max_frames = (TARGET_SAMPLE_RATE as usize) * (max_seconds as usize);
        Self {
            stream_start,
            total_frames_emitted: 0,
            max_frames,
            samples: VecDeque::with_capacity((max_frames.min(48_000 * 35)) * TARGET_CHANNELS),
            mono_16k: VecDeque::with_capacity(64_000),
            live_rms_db: -60.0,
        }
    }

    fn append_stereo_i16(&mut self, chunk: &[i16]) {
        let frames = chunk.len() / TARGET_CHANNELS;
        if frames == 0 {
            return;
        }
        let mut sq_sum = 0.0f64;
        for &s in chunk {
            self.samples.push_back(s);
            let f = s as f64 / i16::MAX as f64;
            sq_sum += f * f;
        }
        let rms = (sq_sum / chunk.len() as f64).sqrt();
        self.live_rms_db = if rms > 1e-6 {
            (20.0 * rms.log10() as f32).clamp(-60.0, 0.0)
        } else {
            -60.0
        };

        // 48kHz stereo -> 16kHz mono (3:1 box-averaged downsample)
        let mut f = 0usize;
        while f + 2 < frames {
            let mut acc = 0.0f32;
            for k in 0..3 {
                let base = (f + k) * TARGET_CHANNELS;
                let l = chunk[base] as f32 / i16::MAX as f32;
                let r = chunk[base + 1] as f32 / i16::MAX as f32;
                acc += (l + r) * 0.5;
            }
            self.mono_16k.push_back(acc / 3.0);
            f += 3;
        }
        if self.mono_16k.len() > 64_000 {
            let excess = self.mono_16k.len() - 64_000;
            self.mono_16k.drain(..excess);
        }

        self.total_frames_emitted += frames as u64;
        let max_samples = self.max_frames * TARGET_CHANNELS;
        if self.samples.len() > max_samples {
            let excess = (self.samples.len() - max_samples) & !1;
            self.samples.drain(..excess);
        }
    }

    fn ram_bytes(&self) -> usize {
        self.samples.len() * std::mem::size_of::<i16>()
    }

    /// Extract exact wall-clock window `[start .. end]` as 48kHz stereo s16le PCM.
    fn slice_window(&self, start: Instant, end: Instant) -> Vec<i16> {
        if end <= start {
            return Vec::new();
        }
        let start_frame = start
            .saturating_duration_since(self.stream_start)
            .as_secs_f64()
            * TARGET_SAMPLE_RATE as f64;
        let end_frame = end
            .saturating_duration_since(self.stream_start)
            .as_secs_f64()
            * TARGET_SAMPLE_RATE as f64;

        let req_start = start_frame.round() as u64;
        let req_end = end_frame.round() as u64;
        if req_end <= req_start {
            return Vec::new();
        }
        let req_frames = (req_end - req_start) as usize;
        let mut out = vec![0i16; req_frames * TARGET_CHANNELS];

        let avail_frames = (self.samples.len() / TARGET_CHANNELS) as u64;
        let ring_end = self.total_frames_emitted;
        let ring_start = ring_end.saturating_sub(avail_frames);

        // Compute overlap between requested [req_start, req_end) and available [ring_start, ring_end)
        let copy_start = req_start.max(ring_start);
        let copy_end = req_end.min(ring_end);
        if copy_end <= copy_start {
            return out;
        }

        let src_frame_offset = (copy_start - ring_start) as usize;
        let dst_frame_offset = (copy_start - req_start) as usize;
        let copy_frames = (copy_end - copy_start) as usize;

        let src_sample_off = src_frame_offset * TARGET_CHANNELS;
        let dst_sample_off = dst_frame_offset * TARGET_CHANNELS;
        let copy_samples = copy_frames * TARGET_CHANNELS;

        for i in 0..copy_samples {
            if let Some(&val) = self.samples.get(src_sample_off + i) {
                out[dst_sample_off + i] = val;
            }
        }
        out
    }
}

/// Decoupled in-memory WASAPI audio ring buffer. Never blocks video capture.
pub struct AudioRamRing {
    pub label: String,
    stop_flag: Arc<AtomicBool>,
    ring: Arc<Mutex<RamRingInner>>,
    capture_join: Option<std::thread::JoinHandle<()>>,
    pacer_join: Option<std::thread::JoinHandle<()>>,
}

impl AudioRamRing {
    pub fn start_loopback(
        device_name: Option<String>,
        max_seconds: u32,
        gain: f32,
    ) -> Result<Self, String> {
        Self::start_inner(true, device_name, None, max_seconds, gain)
    }

    pub fn start_process_loopback(
        target_pid: u32,
        app_label: String,
        max_seconds: u32,
        gain: f32,
    ) -> Result<Self, String> {
        Self::start_inner(true, None, Some((target_pid, app_label)), max_seconds, gain)
    }

    pub fn start_mic(
        device_name: Option<String>,
        max_seconds: u32,
        gain: f32,
    ) -> Result<Self, String> {
        Self::start_inner(false, device_name, None, max_seconds, gain)
    }

    fn start_inner(
        is_loopback: bool,
        device_name: Option<String>,
        process_loopback: Option<(u32, String)>,
        max_seconds: u32,
        gain: f32,
    ) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let staging = Arc::new(Mutex::new(StagingQueue::new()));

        let (label, capture_join) = if let Some((pid, app_name)) = process_loopback {
            spawn_wasapi_process_loopback(pid, app_name, gain, stop_flag.clone(), staging.clone())?
        } else {
            spawn_cpal_capture(
                is_loopback,
                device_name,
                gain,
                stop_flag.clone(),
                staging.clone(),
            )?
        };

        let stream_start = Instant::now();
        let ring = Arc::new(Mutex::new(RamRingInner::new(stream_start, max_seconds)));
        let ring_pacer = ring.clone();
        let stop_pacer = stop_flag.clone();

        let pacer_join = std::thread::spawn(move || {
            let _timer = HighResTimerGuard::acquire();
            // Clear any pre-start samples so t=0 aligns cleanly
            staging.lock().samples.clear();
            let mut scratch = Vec::with_capacity(960 * TARGET_CHANNELS);

            while !stop_pacer.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                let now = Instant::now();
                let target_frames = (now.duration_since(stream_start).as_secs_f64()
                    * TARGET_SAMPLE_RATE as f64)
                    .round() as u64;

                let emitted = ring_pacer.lock().total_frames_emitted;
                let needed = target_frames.saturating_sub(emitted) as usize;
                if needed > 0 {
                    // Cap single burst to 250ms in case of system sleep/wake
                    let capped = needed.min((TARGET_SAMPLE_RATE / 4) as usize);
                    staging.lock().pop_frames_padded(capped, &mut scratch);
                    ring_pacer.lock().append_stereo_i16(&scratch);
                }
            }
        });

        Ok(Self {
            label,
            stop_flag,
            ring,
            capture_join: Some(capture_join),
            pacer_join: Some(pacer_join),
        })
    }

    pub fn ram_bytes(&self) -> usize {
        self.ring.lock().ram_bytes()
    }

    pub fn live_rms_db(&self) -> f32 {
        self.ring.lock().live_rms_db
    }

    pub fn live_rms_and_mono_16k(&self, count: usize) -> (f32, Vec<f32>) {
        let g = self.ring.lock();
        let db = g.live_rms_db;
        let avail = g.mono_16k.len();
        if avail < count {
            let mut out = vec![0.0f32; count];
            let offset = count - avail;
            for (i, &v) in g.mono_16k.iter().enumerate() {
                out[offset + i] = v;
            }
            (db, out)
        } else {
            let skip = avail - count;
            let out: Vec<f32> = g.mono_16k.iter().skip(skip).copied().collect();
            (db, out)
        }
    }

    pub fn write_window_pcm(
        &self,
        start: Instant,
        end: Instant,
        out_path: &Path,
    ) -> Result<bool, String> {
        let samples = self.ring.lock().slice_window(start, end);
        if samples.is_empty() {
            return Ok(false);
        }
        write_s16le_file(out_path, &samples)?;
        Ok(true)
    }

    pub fn stop(mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(j) = self.pacer_join.take() {
            let _ = j.join();
        }
        if let Some(j) = self.capture_join.take() {
            let _ = j.join();
        }
    }
}

/// Wall-clock-locked silence-padded PCM file recorder for manual start/stop recording.
pub struct ManualPcmRecorder {
    pub path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    capture_join: Option<std::thread::JoinHandle<()>>,
    pacer_join: Option<std::thread::JoinHandle<()>>,
}

impl ManualPcmRecorder {
    pub fn start(
        is_loopback: bool,
        device_name: Option<String>,
        out_path: PathBuf,
        gain: f32,
        stream_start: Instant,
    ) -> Result<Self, String> {
        Self::start_inner(is_loopback, device_name, None, out_path, gain, stream_start)
    }

    pub fn start_process_loopback(
        target_pid: u32,
        app_label: String,
        out_path: PathBuf,
        gain: f32,
        stream_start: Instant,
    ) -> Result<Self, String> {
        Self::start_inner(
            true,
            None,
            Some((target_pid, app_label)),
            out_path,
            gain,
            stream_start,
        )
    }

    fn start_inner(
        is_loopback: bool,
        device_name: Option<String>,
        process_loopback: Option<(u32, String)>,
        out_path: PathBuf,
        gain: f32,
        stream_start: Instant,
    ) -> Result<Self, String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let staging = Arc::new(Mutex::new(StagingQueue::new()));

        let (_label, capture_join) = if let Some((pid, app_name)) = process_loopback {
            spawn_wasapi_process_loopback(pid, app_name, gain, stop_flag.clone(), staging.clone())?
        } else {
            spawn_cpal_capture(
                is_loopback,
                device_name,
                gain,
                stop_flag.clone(),
                staging.clone(),
            )?
        };

        let file = File::create(&out_path)
            .map_err(|e| format!("Failed to create manual PCM file: {e}"))?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        let stop_pacer = stop_flag.clone();

        let pacer_join = std::thread::spawn(move || {
            let _timer = HighResTimerGuard::acquire();
            staging.lock().samples.clear();
            let mut emitted: u64 = 0;
            let mut scratch = Vec::with_capacity(960 * TARGET_CHANNELS);
            let mut bytes = Vec::with_capacity(960 * TARGET_CHANNELS * 2);

            while !stop_pacer.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                let now = Instant::now();
                let target_frames = (now.saturating_duration_since(stream_start).as_secs_f64()
                    * TARGET_SAMPLE_RATE as f64)
                    .round() as u64;
                let needed = target_frames.saturating_sub(emitted) as usize;
                if needed > 0 {
                    let capped = needed.min((TARGET_SAMPLE_RATE / 4) as usize);
                    staging.lock().pop_frames_padded(capped, &mut scratch);
                    bytes.clear();
                    for &s in &scratch {
                        bytes.extend_from_slice(&s.to_le_bytes());
                    }
                    let _ = writer.write_all(&bytes);
                    emitted += capped as u64;
                }
            }
            let _ = writer.flush();
        });

        Ok(Self {
            path: out_path,
            stop_flag,
            capture_join: Some(capture_join),
            pacer_join: Some(pacer_join),
        })
    }

    pub fn stop(mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(j) = self.pacer_join.take() {
            let _ = j.join();
        }
        if let Some(j) = self.capture_join.take() {
            let _ = j.join();
        }
    }
}

fn write_s16le_file(path: &Path, samples: &[i16]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("PCM create failed: {e}"))?;
    let mut writer = BufWriter::with_capacity(256 * 1024, file);
    let mut chunk_bytes = Vec::with_capacity(16384);
    for slice in samples.chunks(8192) {
        chunk_bytes.clear();
        for &s in slice {
            chunk_bytes.extend_from_slice(&s.to_le_bytes());
        }
        writer
            .write_all(&chunk_bytes)
            .map_err(|e| format!("PCM write failed: {e}"))?;
    }
    writer.flush().map_err(|e| format!("PCM flush failed: {e}"))
}

/// True Windows 10 (20348+) / Windows 11 WASAPI Process Loopback capture via `ActivateAudioInterfaceAsync`.
/// Captures ONLY audio belonging to `target_pid` (and its child process tree), excluding Discord/browsers!
#[cfg(target_os = "windows")]
fn spawn_wasapi_process_loopback(
    target_pid: u32,
    app_label: String,
    gain: f32,
    stop_flag: Arc<AtomicBool>,
    staging: Arc<Mutex<StagingQueue>>,
) -> Result<(String, std::thread::JoinHandle<()>), String> {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::AtomicU32;
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    #[derive(Copy, Clone)]
    struct Guid {
        d1: u32,
        d2: u16,
        d3: u16,
        d4: [u8; 8],
    }

    const IID_IUNKNOWN: Guid = Guid {
        d1: 0x00000000,
        d2: 0x0000,
        d3: 0x0000,
        d4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    const IID_IAGILEOBJECT: Guid = Guid {
        d1: 0x94EA2B94,
        d2: 0xE9CC,
        d3: 0x49E0,
        d4: [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
    };
    const IID_COMPLETION_HANDLER: Guid = Guid {
        d1: 0x41D949AB,
        d2: 0x9862,
        d3: 0x444A,
        d4: [0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB],
    };
    const IID_IAUDIOCLIENT: Guid = Guid {
        d1: 0x1CB9AD4C,
        d2: 0xDBFA,
        d3: 0x4C32,
        d4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
    };
    const IID_IAUDIOCAPTURECLIENT: Guid = Guid {
        d1: 0xC8ADBD64,
        d2: 0xE71E,
        d3: 0x48A0,
        d4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
    };

    #[repr(C)]
    struct AudioClientProcessLoopbackParams {
        target_process_id: u32,
        process_loopback_mode: u32, // 0 = INCLUDE_TARGET_PROCESS_TREE
    }

    #[repr(C)]
    struct AudioClientActivationParams {
        activation_type: u32, // 1 = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
        process_loopback_params: AudioClientProcessLoopbackParams,
    }

    #[repr(C)]
    struct PropVariantBlob {
        vt: u16, // VT_BLOB = 65
        w1: u16,
        w2: u16,
        w3: u16,
        cb_size: u32,
        _pad: u32,
        p_blob_data: *mut u8,
    }

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16, // WAVE_FORMAT_PCM = 1
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    struct CompletionVtbl {
        qi: unsafe extern "system" fn(*mut CompletionHandler, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut CompletionHandler) -> u32,
        release: unsafe extern "system" fn(*mut CompletionHandler) -> u32,
        activate_completed: unsafe extern "system" fn(*mut CompletionHandler, *mut c_void) -> i32,
    }

    #[repr(C)]
    struct CompletionHandler {
        vtbl: *const CompletionVtbl,
        refs: AtomicU32,
        done: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    }

    unsafe extern "system" fn ch_qi(
        this: *mut CompletionHandler,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32 {
        let eq = |a: &Guid, b: &Guid| a.d1 == b.d1 && a.d2 == b.d2 && a.d3 == b.d3 && a.d4 == b.d4;
        if eq(&*riid, &IID_IUNKNOWN)
            || eq(&*riid, &IID_IAGILEOBJECT)
            || eq(&*riid, &IID_COMPLETION_HANDLER)
        {
            *ppv = this as *mut c_void;
            (*this).refs.fetch_add(1, Ordering::Relaxed);
            0
        } else {
            *ppv = std::ptr::null_mut();
            -2147467262 // E_NOINTERFACE
        }
    }
    unsafe extern "system" fn ch_addref(this: *mut CompletionHandler) -> u32 {
        (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
    }
    unsafe extern "system" fn ch_release(this: *mut CompletionHandler) -> u32 {
        let prev = (*this).refs.fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            drop(Box::from_raw(this));
        }
        prev - 1
    }
    unsafe extern "system" fn ch_completed(
        this: *mut CompletionHandler,
        _op: *mut c_void,
    ) -> i32 {
        let (lock, cvar) = &*(*this).done;
        if let Ok(mut guard) = lock.lock() {
            *guard = true;
            cvar.notify_all();
        }
        0
    }

    static CH_VTBL: CompletionVtbl = CompletionVtbl {
        qi: ch_qi,
        add_ref: ch_addref,
        release: ch_release,
        activate_completed: ch_completed,
    };

    type ActivateAudioInterfaceAsyncFn = unsafe extern "system" fn(
        *const u16,
        *const Guid,
        *mut PropVariantBlob,
        *mut CompletionHandler,
        *mut *mut c_void,
    ) -> i32;

    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let stop_cap = stop_flag.clone();

    let join = std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32);

        let mmdev_w: Vec<u16> = OsStr::new("mmdevapi.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let h_mmdev = LoadLibraryW(mmdev_w.as_ptr());
        let activate_fn = if !h_mmdev.is_null() {
            GetProcAddress(h_mmdev, b"ActivateAudioInterfaceAsync\0".as_ptr())
                .map(|f| std::mem::transmute::<_, ActivateAudioInterfaceAsyncFn>(f))
        } else {
            None
        };
        let Some(activate_async) = activate_fn else {
            let _ = tx.send(Err("ActivateAudioInterfaceAsync unavailable.".to_string()));
            CoUninitialize();
            return;
        };

        let done = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let handler = Box::into_raw(Box::new(CompletionHandler {
            vtbl: &CH_VTBL,
            refs: AtomicU32::new(1),
            done: done.clone(),
        }));

        let mut act_params = AudioClientActivationParams {
            activation_type: 1, // AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK
            process_loopback_params: AudioClientProcessLoopbackParams {
                target_process_id: target_pid,
                process_loopback_mode: 0, // INCLUDE_TARGET_PROCESS_TREE
            },
        };
        let mut prop = PropVariantBlob {
            vt: 65, // VT_BLOB
            w1: 0,
            w2: 0,
            w3: 0,
            cb_size: std::mem::size_of::<AudioClientActivationParams>() as u32,
            _pad: 0,
            p_blob_data: &mut act_params as *mut _ as *mut u8,
        };

        let dev_id: Vec<u16> = OsStr::new("VAD\\Process_Loopback")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut async_op: *mut c_void = std::ptr::null_mut();
        let hr = activate_async(
            dev_id.as_ptr(),
            &IID_IAUDIOCLIENT,
            &mut prop,
            handler,
            &mut async_op,
        );
        if hr < 0 || async_op.is_null() {
            let _ = tx.send(Err(format!("Process loopback activation failed (0x{:08X})", hr as u32)));
            ch_release(handler);
            CoUninitialize();
            return;
        }

        let (lock, cvar) = &*done;
        let signaled = {
            let g = lock.lock().unwrap();
            let (g, _) = cvar
                .wait_timeout_while(g, Duration::from_secs(3), |ready| !*ready)
                .unwrap();
            *g
        };
        if !signaled {
            let _ = tx.send(Err("Timed out waiting for process loopback.".to_string()));
            ch_release(handler);
            CoUninitialize();
            return;
        }

        // IActivateAudioInterfaceAsyncOperation::GetActivateResult (vtable index 3)
        type GetActivateResultFn =
            unsafe extern "system" fn(*mut c_void, *mut i32, *mut *mut c_void) -> i32;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
        let op_vtbl = *(async_op as *const *const *const c_void);
        let get_result: GetActivateResultFn = std::mem::transmute(*op_vtbl.add(3));
        let op_release: ReleaseFn = std::mem::transmute(*op_vtbl.add(2));

        let mut act_hr: i32 = 0;
        let mut audio_client: *mut c_void = std::ptr::null_mut();
        let res_hr = get_result(async_op, &mut act_hr, &mut audio_client);
        op_release(async_op);
        ch_release(handler);

        if res_hr < 0 || act_hr < 0 || audio_client.is_null() {
            let _ = tx.send(Err(format!(
                "Process loopback rejected by OS (0x{:08X})",
                act_hr as u32
            )));
            CoUninitialize();
            return;
        }

        // IAudioClient vtable indices:
        //  2: Release
        //  3: Initialize(ShareMode, StreamFlags, hnsBufferDuration, hnsPeriodicity, pFormat, AudioSessionGuid)
        // 10: Start()
        // 11: Stop()
        // 14: GetService(riid, ppv)
        type InitFn = unsafe extern "system" fn(
            *mut c_void,
            u32,
            u32,
            i64,
            i64,
            *const WaveFormatEx,
            *const Guid,
        ) -> i32;
        type VoidHrFn = unsafe extern "system" fn(*mut c_void) -> i32;
        type GetServiceFn =
            unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;

        let ac_vtbl = *(audio_client as *const *const *const c_void);
        let ac_release: ReleaseFn = std::mem::transmute(*ac_vtbl.add(2));
        let ac_init: InitFn = std::mem::transmute(*ac_vtbl.add(3));
        let ac_start: VoidHrFn = std::mem::transmute(*ac_vtbl.add(10));
        let ac_stop: VoidHrFn = std::mem::transmute(*ac_vtbl.add(11));
        let ac_get_service: GetServiceFn = std::mem::transmute(*ac_vtbl.add(14));

        let fmt = WaveFormatEx {
            w_format_tag: 1, // PCM
            n_channels: 2,
            n_samples_per_sec: TARGET_SAMPLE_RATE,
            n_avg_bytes_per_sec: TARGET_SAMPLE_RATE * 4,
            n_block_align: 4,
            w_bits_per_sample: 16,
            cb_size: 0,
        };
        // AUDCLNT_SHAREMODE_SHARED = 0
        // AUDCLNT_STREAMFLAGS_LOOPBACK (0x00020000) | AUTOCONVERTPCM (0x80000000) | SRC_DEFAULT_QUALITY (0x08000000)
        const FLAGS: u32 = 0x0002_0000 | 0x8000_0000 | 0x0800_0000;
        let init_hr = ac_init(audio_client, 0, FLAGS, 1_000_000, 0, &fmt, std::ptr::null());
        if init_hr < 0 {
            let _ = tx.send(Err(format!(
                "Process loopback Initialize failed (0x{:08X})",
                init_hr as u32
            )));
            ac_release(audio_client);
            CoUninitialize();
            return;
        }

        let mut cap_client: *mut c_void = std::ptr::null_mut();
        let svc_hr = ac_get_service(audio_client, &IID_IAUDIOCAPTURECLIENT, &mut cap_client);
        if svc_hr < 0 || cap_client.is_null() {
            let _ = tx.send(Err("Failed to get IAudioCaptureClient.".to_string()));
            ac_release(audio_client);
            CoUninitialize();
            return;
        }

        if ac_start(audio_client) < 0 {
            let _ = tx.send(Err("Failed to start process loopback stream.".to_string()));
            let cc_vtbl = *(cap_client as *const *const *const c_void);
            let cc_release: ReleaseFn = std::mem::transmute(*cc_vtbl.add(2));
            cc_release(cap_client);
            ac_release(audio_client);
            CoUninitialize();
            return;
        }

        let _ = tx.send(Ok(format!("App: {app_label}")));

        // IAudioCaptureClient vtable:
        // 2: Release
        // 3: GetBuffer(ppData, pNumFramesToRead, pdwFlags, pu64DevicePosition, pu64QPCPosition)
        // 4: ReleaseBuffer(NumFramesRead)
        // 5: GetNextPacketSize(pNumFramesInNextPacket)
        type GetBufferFn = unsafe extern "system" fn(
            *mut c_void,
            *mut *mut u8,
            *mut u32,
            *mut u32,
            *mut u64,
            *mut u64,
        ) -> i32;
        type ReleaseBufferFn = unsafe extern "system" fn(*mut c_void, u32) -> i32;
        type GetNextPacketFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;

        let cc_vtbl = *(cap_client as *const *const *const c_void);
        let cc_release: ReleaseFn = std::mem::transmute(*cc_vtbl.add(2));
        let cc_get_buf: GetBufferFn = std::mem::transmute(*cc_vtbl.add(3));
        let cc_rel_buf: ReleaseBufferFn = std::mem::transmute(*cc_vtbl.add(4));
        let cc_next_pkt: GetNextPacketFn = std::mem::transmute(*cc_vtbl.add(5));

        let mut scaled = Vec::with_capacity(4800 * 2);
        while !stop_cap.load(Ordering::Relaxed) {
            let mut pkt_frames: u32 = 0;
            while cc_next_pkt(cap_client, &mut pkt_frames) == 0 && pkt_frames > 0 {
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;
                let mut dev_pos: u64 = 0;
                let mut qpc_pos: u64 = 0;
                if cc_get_buf(
                    cap_client,
                    &mut data_ptr,
                    &mut num_frames,
                    &mut flags,
                    &mut dev_pos,
                    &mut qpc_pos,
                ) == 0
                {
                    let total_samples = (num_frames as usize) * 2;
                    scaled.clear();
                    if (flags & 0x2) != 0 || data_ptr.is_null() {
                        // AUDCLNT_BUFFERFLAGS_SILENT
                        scaled.resize(total_samples, 0);
                    } else {
                        let raw = std::slice::from_raw_parts(data_ptr as *const i16, total_samples);
                        for &s in raw {
                            let f = (s as f32 / i16::MAX as f32) * gain;
                            scaled.push(clamp_i16(f));
                        }
                    }
                    staging.lock().push(&scaled);
                    let _ = cc_rel_buf(cap_client, num_frames);
                } else {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(8));
        }

        let _ = ac_stop(audio_client);
        cc_release(cap_client);
        ac_release(audio_client);
        CoUninitialize();
    });

    match rx.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(label)) => Ok((label, join)),
        Ok(Err(e)) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = join.join();
            Err("Timed out starting process loopback.".to_string())
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn spawn_wasapi_process_loopback(
    _target_pid: u32,
    _app_label: String,
    _gain: f32,
    _stop_flag: Arc<AtomicBool>,
    _staging: Arc<Mutex<StagingQueue>>,
) -> Result<(String, std::thread::JoinHandle<()>), String> {
    Err("Per-app process loopback requires Windows 10/11.".to_string())
}

fn spawn_cpal_capture(
    is_loopback: bool,
    device_name: Option<String>,
    gain: f32,
    stop_flag: Arc<AtomicBool>,
    staging: Arc<Mutex<StagingQueue>>,
) -> Result<(String, std::thread::JoinHandle<()>), String> {
    let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
    let stop_cap = stop_flag.clone();

    let join = std::thread::spawn(move || {
        let host = cpal::default_host();
        let device = if is_loopback {
            if let Some(ref target) = device_name {
                host.output_devices()
                    .ok()
                    .and_then(|mut ds| {
                        ds.find(|d| d.name().ok().as_deref() == Some(target.as_str()))
                    })
                    .or_else(|| host.default_output_device())
            } else {
                host.default_output_device()
            }
        } else if let Some(ref target) = device_name {
            host.input_devices()
                .ok()
                .and_then(|mut ds| {
                    ds.find(|d| d.name().ok().as_deref() == Some(target.as_str()))
                })
                .or_else(|| host.default_input_device())
        } else {
            host.default_input_device()
        };

        let Some(dev) = device else {
            let _ = tx.send(Err(if is_loopback {
                "No output audio device found for loopback.".to_string()
            } else {
                "No microphone input device found.".to_string()
            }));
            return;
        };

        let label = dev.name().unwrap_or_else(|_| {
            if is_loopback {
                "System Audio".to_string()
            } else {
                "Microphone".to_string()
            }
        });

        let supported = if is_loopback {
            dev.default_output_config()
        } else {
            dev.default_input_config()
        };
        let Ok(supported) = supported else {
            let _ = tx.send(Err("Failed to query audio device config.".to_string()));
            return;
        };
        let config: StreamConfig = supported.clone().into();
        let in_rate = config.sample_rate.0;
        let in_ch = config.channels as usize;

        match build_resampled_stream(
            &dev,
            supported.sample_format(),
            &config,
            in_rate,
            in_ch,
            gain,
            staging,
        ) {
            Ok(stream) => {
                if let Err(e) = stream.play() {
                    let _ = tx.send(Err(format!("Audio play failed: {e}")));
                    return;
                }
                let _ = tx.send(Ok(label));
                while !stop_cap.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
                drop(stream);
            }
            Err(e) => {
                let _ = tx.send(Err(e));
            }
        }
    });

    match rx.recv_timeout(Duration::from_secs(3)) {
        Ok(Ok(label)) => Ok((label, join)),
        Ok(Err(e)) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = join.join();
            Err(e)
        }
        Err(_) => {
            stop_flag.store(true, Ordering::Relaxed);
            let _ = join.join();
            Err("Timed out starting audio capture device.".to_string())
        }
    }
}

fn clamp_i16(v: f32) -> i16 {
    (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16
}

fn convert_and_push(
    samples: &[f32],
    in_ch: usize,
    in_rate: u32,
    gain: f32,
    staging: &Arc<Mutex<StagingQueue>>,
) {
    if in_ch == 0 || samples.is_empty() {
        return;
    }
    let in_frames = samples.len() / in_ch;
    if in_frames == 0 {
        return;
    }

    let get_lr = |f: usize| -> (f32, f32) {
        let base = f * in_ch;
        let l = samples[base] * gain;
        let r = if in_ch >= 2 {
            samples[base + 1] * gain
        } else {
            l
        };
        (l, r)
    };

    if in_rate == TARGET_SAMPLE_RATE {
        let mut out = Vec::with_capacity(in_frames * 2);
        for f in 0..in_frames {
            let (l, r) = get_lr(f);
            out.push(clamp_i16(l));
            out.push(clamp_i16(r));
        }
        staging.lock().push(&out);
    } else {
        let ratio = in_rate as f64 / TARGET_SAMPLE_RATE as f64;
        let out_frames = ((in_frames as f64) / ratio).round().max(1.0) as usize;
        let mut out = Vec::with_capacity(out_frames * 2);
        for i in 0..out_frames {
            let pos = (i as f64) * ratio;
            let idx = (pos as usize).min(in_frames - 1);
            let frac = (pos - idx as f64) as f32;
            let next = (idx + 1).min(in_frames - 1);
            let (l0, r0) = get_lr(idx);
            let (l1, r1) = get_lr(next);
            out.push(clamp_i16(l0 + (l1 - l0) * frac));
            out.push(clamp_i16(r0 + (r1 - r0) * frac));
        }
        staging.lock().push(&out);
    }
}

fn build_resampled_stream(
    dev: &cpal::Device,
    format: SampleFormat,
    config: &StreamConfig,
    in_rate: u32,
    in_ch: usize,
    gain: f32,
    staging: Arc<Mutex<StagingQueue>>,
) -> Result<Stream, String> {
    let err_fn = |err| eprintln!("audio stream error: {err}");
    match format {
        SampleFormat::F32 => dev
            .build_input_stream(
                config,
                move |data: &[f32], _| {
                    convert_and_push(data, in_ch, in_rate, gain, &staging);
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("Build F32 stream failed: {e}")),
        SampleFormat::I16 => dev
            .build_input_stream(
                config,
                move |data: &[i16], _| {
                    let norm: Vec<f32> = data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                    convert_and_push(&norm, in_ch, in_rate, gain, &staging);
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("Build I16 stream failed: {e}")),
        SampleFormat::U16 => dev
            .build_input_stream(
                config,
                move |data: &[u16], _| {
                    let norm: Vec<f32> = data
                        .iter()
                        .map(|&s| (s as f32 - 32768.0) / 32768.0)
                        .collect();
                    convert_and_push(&norm, in_ch, in_rate, gain, &staging);
                },
                err_fn,
                None,
            )
            .map_err(|e| format!("Build U16 stream failed: {e}")),
        other => Err(format!("Unsupported sample format: {other:?}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ram_ring_slices_exact_wall_clock_window_and_pads_gaps() {
        let t0 = Instant::now();
        let mut ring = RamRingInner::new(t0, 5);
        // Push 1 second of constant marker value 1234 (48000 stereo frames = 96000 i16s)
        let one_sec = vec![1234i16; TARGET_SAMPLE_RATE as usize * TARGET_CHANNELS];
        ring.append_stereo_i16(&one_sec);

        // Request 0.5s .. 1.0s -> should be 24000 stereo frames all equal to 1234
        let sliced = ring.slice_window(
            t0 + Duration::from_millis(500),
            t0 + Duration::from_millis(1000),
        );
        assert_eq!(sliced.len(), (TARGET_SAMPLE_RATE as usize / 2) * TARGET_CHANNELS);
        assert_eq!(sliced[0], 1234);
        assert_eq!(*sliced.last().unwrap(), 1234);

        // Request 0.5s .. 1.5s -> second half past emitted end should be silence (0)
        let padded = ring.slice_window(
            t0 + Duration::from_millis(500),
            t0 + Duration::from_millis(1500),
        );
        assert_eq!(padded.len(), TARGET_SAMPLE_RATE as usize * TARGET_CHANNELS);
        assert_eq!(padded[0], 1234);
        assert_eq!(*padded.last().unwrap(), 0);
    }
}

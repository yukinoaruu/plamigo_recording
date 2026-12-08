use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::Local;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;

use crate::audio::devices::is_loopback_name;
use crate::audio::encoder::{MultiTrackWriter, TARGET_SAMPLE_RATE};
use crate::audio::resampler::{compute_level, ChannelResampler};
use crate::audio::types::{AudioFormat, AudioLevels, RecordingResult, StartRecordingOptions, TrackMode};

// ── SCK callback channel (macOS only) ──────────────────────────────────────
#[cfg(target_os = "macos")]
static SCK_SENDER: Mutex<Option<Sender<Vec<f32>>>> = Mutex::new(None);

#[cfg(target_os = "macos")]
extern "C" fn sck_bridge_callback(ptr: *const f32, count: i32) {
    if count > 0 && !ptr.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(ptr, count as usize) };
        if let Some(tx) = SCK_SENDER.lock().as_ref() {
            let _ = tx.try_send(slice.to_vec());
        }
    }
}

// ── Monitoring channel (mic levels before recording) ───────────────────────
static MONITOR_MIC_SENDER: Mutex<Option<Sender<Vec<f32>>>> = Mutex::new(None);
static MONITOR_STOP: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

pub struct AudioEngine {
    is_recording: Arc<AtomicBool>,
    is_paused: Arc<AtomicBool>,
    is_mic_muted: Arc<AtomicBool>,
    levels: Arc<Mutex<AudioLevels>>,
    active_session: Arc<Mutex<Option<ActiveSession>>>,
}

struct ActiveSession {
    start_time: Instant,
    session_dir: PathBuf,
    mixed_file: Option<PathBuf>,
    mic_file: Option<PathBuf>,
    system_file: Option<PathBuf>,
    format: AudioFormat,
    track_mode: TrackMode,
    worker_handle: Option<JoinHandle<Result<(), String>>>,
    stop_signal: Arc<AtomicBool>,
}

impl AudioEngine {
    pub fn new() -> Self {
        Self {
            is_recording: Arc::new(AtomicBool::new(false)),
            is_paused: Arc::new(AtomicBool::new(false)),
            is_mic_muted: Arc::new(AtomicBool::new(false)),
            levels: Arc::new(Mutex::new(AudioLevels::default())),
            active_session: Arc::new(Mutex::new(None)),
        }
    }

    pub fn is_recording(&self) -> bool {
        self.is_recording.load(Ordering::SeqCst)
    }

    pub fn is_paused(&self) -> bool {
        self.is_paused.load(Ordering::SeqCst)
    }

    pub fn is_mic_muted(&self) -> bool {
        self.is_mic_muted.load(Ordering::SeqCst)
    }

    pub fn toggle_mic_mute(&self) -> bool {
        let current = self.is_mic_muted.load(Ordering::SeqCst);
        let next = !current;
        self.is_mic_muted.store(next, Ordering::SeqCst);
        next
    }

    pub fn toggle_pause(&self) -> Result<bool, String> {
        if !self.is_recording.load(Ordering::SeqCst) {
            return Err("Cannot pause: recording is not active".to_string());
        }
        let current = self.is_paused.load(Ordering::SeqCst);
        let next = !current;
        self.is_paused.store(next, Ordering::SeqCst);
        Ok(next)
    }

    pub fn get_levels(&self) -> AudioLevels {
        self.levels.lock().clone()
    }

    // ── Monitoring (mic VU before recording) ────────────────────────────────
    pub fn start_monitoring(&self) {
        // Don't start if already recording or monitoring
        if self.is_recording.load(Ordering::SeqCst) {
            return;
        }
        // Stop existing monitor if any
        self.stop_monitoring();

        let stop_flag = Arc::new(AtomicBool::new(false));
        *MONITOR_STOP.lock() = Some(stop_flag.clone());

        let (mic_tx, mic_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(128);
        *MONITOR_MIC_SENDER.lock() = Some(mic_tx.clone());

        let levels_clone = self.levels.clone();
        let stop_clone = stop_flag.clone();
        let is_muted_flag = self.is_mic_muted.clone();

        thread::spawn(move || {
            let host = cpal::default_host();
            let mic_device = match host.default_input_device() {
                Some(d) => d,
                None => {
                    eprintln!("[Monitor] No default mic device");
                    return;
                }
            };

            let mic_config = match mic_device.default_input_config() {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("[Monitor] Mic config error: {}", e);
                    return;
                }
            };

            let mic_sample_format = mic_config.sample_format();
            let tx_clone = mic_tx.clone();

            let stream_res = match mic_sample_format {
                SampleFormat::F32 => mic_device.build_input_stream(
                    &mic_config.into(),
                    move |data: &[f32], _| { let _ = tx_clone.try_send(data.to_vec()); },
                    |err| eprintln!("[Monitor Stream Error] {}", err),
                    None,
                ),
                SampleFormat::I16 => mic_device.build_input_stream(
                    &mic_config.into(),
                    move |data: &[i16], _| {
                        let f32_data: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                        let _ = tx_clone.try_send(f32_data);
                    },
                    |err| eprintln!("[Monitor Stream Error] {}", err),
                    None,
                ),
                _ => mic_device.build_input_stream(
                    &mic_config.into(),
                    move |data: &[u16], _| {
                        let f32_data: Vec<f32> = data.iter().map(|&s| (s as f32 - 32768.0) / 32768.0).collect();
                        let _ = tx_clone.try_send(f32_data);
                    },
                    |err| eprintln!("[Monitor Stream Error] {}", err),
                    None,
                ),
            };

            let stream = match stream_res {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("[Monitor] Failed to build stream: {}", e);
                    return;
                }
            };

            if let Err(e) = stream.play() {
                eprintln!("[Monitor] Failed to play stream: {}", e);
                return;
            }

            println!("[Monitor] Mic monitoring started");
            let mut samples = Vec::with_capacity(2048);
            let mut last_update = Instant::now();

            while !stop_clone.load(Ordering::Relaxed) {
                let is_muted = is_muted_flag.load(Ordering::Relaxed);
                while let Ok(packet) = mic_rx.try_recv() {
                    if is_muted {
                        // When muted, send zeros for VU meter
                        samples.extend(std::iter::repeat(0.0f32).take(packet.len()));
                    } else {
                        samples.extend_from_slice(&packet);
                    }
                }

                if last_update.elapsed() >= Duration::from_millis(40) {
                    let (m_norm, m_db) = compute_level(&samples);
                    samples.clear();
                    let mut lvl = levels_clone.lock();
                    lvl.mic = m_norm;
                    lvl.mic_db = m_db;
                    last_update = Instant::now();
                }

                thread::sleep(Duration::from_millis(10));
            }

            drop(stream);
            println!("[Monitor] Mic monitoring stopped");
        });
    }

    pub fn stop_monitoring(&self) {
        if let Some(flag) = MONITOR_STOP.lock().take() {
            flag.store(true, Ordering::SeqCst);
        }
        *MONITOR_MIC_SENDER.lock() = None;
    }

    // ── Recording ───────────────────────────────────────────────────────────
    pub fn start(&self, opts: StartRecordingOptions) -> Result<(), String> {
        if self.is_recording.load(Ordering::SeqCst) {
            return Err("Recording is already in progress".to_string());
        }

        // Stop monitoring before recording takes over mic
        self.stop_monitoring();

        self.is_paused.store(false, Ordering::SeqCst);

        let now = Local::now();
        let timestamp = now.format("%Y-%m-%d_%H-%M-%S").to_string();
        let session_folder_name = format!("Session_{}", timestamp);
        let base_out = PathBuf::from(&opts.output_dir);
        let session_dir = base_out.join(&session_folder_name);

        std::fs::create_dir_all(&session_dir)
            .map_err(|e| format!("Failed to create folder {:?}: {}", session_dir, e))?;

        let writer = MultiTrackWriter::new(
            &session_dir,
            &format!("recording_{}", timestamp),
            opts.format,
            opts.track_mode,
            opts.mic_gain_db,
            opts.system_gain_db,
        )?;

        let mixed_path = writer.mixed_file_path.clone();
        let mic_path = writer.mic_file_path.clone();
        let sys_path = writer.system_file_path.clone();

        let stop_signal = Arc::new(AtomicBool::new(false));
        let stop_signal_clone = stop_signal.clone();
        let levels_clone = self.levels.clone();
        let is_recording_flag = self.is_recording.clone();
        let is_paused_flag = self.is_paused.clone();
        let is_mic_muted_flag = self.is_mic_muted.clone();

        let mic_id = opts.microphone_id.clone();
        let sys_id = opts.system_audio_id.clone();
        let mic_gain = 10.0f32.powf(opts.mic_gain_db / 20.0);
        let system_gain = 10.0f32.powf(opts.system_gain_db / 20.0);

        let worker_handle = thread::spawn(move || -> Result<(), String> {
            let host = cpal::default_host();

            // ── Mic stream ──────────────────────────────────────────────────
            let mic_device = if let Some(id) = &mic_id {
                host.input_devices()
                    .map_err(|e| format!("Input devices error: {}", e))?
                    .find(|d| d.name().map(|n| n == *id).unwrap_or(false))
            } else {
                host.default_input_device()
            }.ok_or_else(|| "Could not find selected microphone device".to_string())?;

            let mic_name = mic_device.name().unwrap_or_else(|_| "Default Mic".to_string());
            println!("[AudioEngine] Mic active: {}", mic_name);

            let (mic_tx, mic_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(512);
            let (sys_tx, sys_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(512);

            let mic_config = mic_device.default_input_config()
                .map_err(|e| format!("Mic default config error: {}", e))?;
            let mic_sample_rate = mic_config.sample_rate().0;
            let mic_channels = mic_config.channels();
            let mic_sample_format = mic_config.sample_format();

            println!("[AudioEngine] Mic: {}Hz, {}ch, {:?}", mic_sample_rate, mic_channels, mic_sample_format);

            let mic_tx_clone = mic_tx.clone();
            let mic_stream = match mic_sample_format {
                SampleFormat::F32 => mic_device.build_input_stream(
                    &mic_config.into(),
                    move |data: &[f32], _| { let _ = mic_tx_clone.try_send(data.to_vec()); },
                    |err| eprintln!("[Mic Stream Error] {}", err),
                    None,
                ),
                SampleFormat::I16 => mic_device.build_input_stream(
                    &mic_config.into(),
                    move |data: &[i16], _| {
                        let f32_data: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                        let _ = mic_tx_clone.try_send(f32_data);
                    },
                    |err| eprintln!("[Mic Stream Error] {}", err),
                    None,
                ),
                SampleFormat::U16 => mic_device.build_input_stream(
                    &mic_config.into(),
                    move |data: &[u16], _| {
                        let f32_data: Vec<f32> = data.iter().map(|&s| (s as f32 - 32768.0) / 32768.0).collect();
                        let _ = mic_tx_clone.try_send(f32_data);
                    },
                    |err| eprintln!("[Mic Stream Error] {}", err),
                    None,
                ),
                _ => return Err("Unsupported mic sample format".to_string()),
            }.map_err(|e| format!("Failed to build mic stream: {}", e))?;

            mic_stream.play().map_err(|e| format!("Failed to play mic stream: {}", e))?;
            println!("[AudioEngine] Mic stream playing!");

            // ── System Audio ────────────────────────────────────────────────
            let mut sys_sample_rate = TARGET_SAMPLE_RATE;
            let mut sys_channels = 2u16;
            let mut has_sys_source = false;

            #[cfg(target_os = "macos")]
            let mut sck_handle: Option<*mut std::os::raw::c_void> = None;

            #[cfg(target_os = "macos")]
            let is_sck = sys_id.as_deref() == Some("__macos_sck__") || sys_id.is_none();

            #[cfg(target_os = "macos")]
            if is_sck {
                println!("[AudioEngine] Starting ScreenCaptureKit audio tap...");
                *SCK_SENDER.lock() = Some(sys_tx.clone());
                let handle = unsafe { crate::audio::sck_macos::macos_sck::sck_start_audio_capture(sck_bridge_callback) };
                if !handle.is_null() {
                    sck_handle = Some(handle);
                    has_sys_source = true;
                    println!("[AudioEngine] ScreenCaptureKit active!");
                } else {
                    eprintln!("[AudioEngine] SCK failed — recording mic only (grant Screen Recording permission)");
                    // Continue without system audio — mic will still record
                }
            }

            // Fallback: standard cpal loopback device (Windows / non-SCK)
            let _sys_stream = if sys_id.as_deref() != Some("__macos_sck__") {
                let sys_device = if let Some(id) = &sys_id {
                    if id == "__wasapi_default_loopback__" {
                        #[cfg(target_os = "windows")]
                        { host.default_output_device() }
                        #[cfg(not(target_os = "windows"))]
                        { None }
                    } else {
                        host.input_devices()
                            .map_err(|e| format!("Input devices error: {}", e))?
                            .find(|d| d.name().map(|n| n == *id).unwrap_or(false))
                    }
                } else {
                    host.input_devices()
                        .ok()
                        .and_then(|mut devs| devs.find(|d| d.name().map(|n| is_loopback_name(&n)).unwrap_or(false)))
                };

                if let Some(sys_dev) = sys_device {
                    let conf_res = sys_dev.default_input_config()
                        .or_else(|_| sys_dev.default_output_config());

                    if let Ok(sys_config) = conf_res {
                        sys_sample_rate = sys_config.sample_rate().0;
                        sys_channels = sys_config.channels();
                        let sys_sample_format = sys_config.sample_format();
                        let sys_tx_clone = sys_tx.clone();

                        let stream_res = match sys_sample_format {
                            SampleFormat::F32 => sys_dev.build_input_stream(
                                &sys_config.into(),
                                move |data: &[f32], _| { let _ = sys_tx_clone.try_send(data.to_vec()); },
                                |err| eprintln!("[Sys Stream Error] {}", err),
                                None,
                            ),
                            SampleFormat::I16 => sys_dev.build_input_stream(
                                &sys_config.into(),
                                move |data: &[i16], _| {
                                    let f32_data: Vec<f32> = data.iter().map(|&s| s as f32 / 32768.0).collect();
                                    let _ = sys_tx_clone.try_send(f32_data);
                                },
                                |err| eprintln!("[Sys Stream Error] {}", err),
                                None,
                            ),
                            SampleFormat::U16 => sys_dev.build_input_stream(
                                &sys_config.into(),
                                move |data: &[u16], _| {
                                    let f32_data: Vec<f32> = data.iter().map(|&s| (s as f32 - 32768.0) / 32768.0).collect();
                                    let _ = sys_tx_clone.try_send(f32_data);
                                },
                                |err| eprintln!("[Sys Stream Error] {}", err),
                                None,
                            ),
                            _ => Err(cpal::BuildStreamError::DeviceNotAvailable),
                        };

                        if let Ok(stream) = stream_res {
                            let _ = stream.play();
                            has_sys_source = true;
                            Some(stream)
                        } else { None }
                    } else { None }
                } else { None }
            } else { None };

            println!("[AudioEngine] System source: {}", has_sys_source);

            let mut mic_resampler = ChannelResampler::new(mic_sample_rate, mic_channels);
            let mut sys_resampler = ChannelResampler::new(sys_sample_rate, sys_channels);
            let mut multi_writer = writer;

            let mut mic_48k_buf = Vec::with_capacity(8192);
            let mut sys_48k_buf = Vec::with_capacity(8192);

            let mut mic_level_samples = Vec::with_capacity(2048);
            let mut sys_level_samples = Vec::with_capacity(2048);

            let mut last_meter_update = Instant::now();
            // Track how long we've had mic data without sys arriving (for drift protection)
            let mut sys_stall_frames: u64 = 0;

            while !stop_signal_clone.load(Ordering::Relaxed) {
                let is_paused = is_paused_flag.load(Ordering::Relaxed);
                let is_mic_muted = is_mic_muted_flag.load(Ordering::Relaxed);

                // ── Drain mic ──────────────────────────────────────────────
                while let Ok(packet) = mic_rx.try_recv() {
                    if is_mic_muted {
                        // Produce silence packets when mic is muted
                        let silence_packet = vec![0.0f32; packet.len()];
                        mic_resampler.process(&silence_packet, &mut mic_48k_buf);
                        for _ in 0..packet.len() {
                            mic_level_samples.push(0.0f32);
                        }
                    } else {
                        mic_resampler.process(&packet, &mut mic_48k_buf);
                        for &s in &packet {
                            mic_level_samples.push(s * mic_gain);
                        }
                    }
                }

                // ── Drain sys ──────────────────────────────────────────────
                while let Ok(packet) = sys_rx.try_recv() {
                    sys_resampler.process(&packet, &mut sys_48k_buf);
                    for &s in &packet {
                        sys_level_samples.push(s * system_gain);
                    }
                }

                // ── Write frames ───────────────────────────────────────────
                if is_paused {
                    // While paused: discard incoming audio data so it never gets recorded
                    mic_48k_buf.clear();
                    sys_48k_buf.clear();
                    sys_stall_frames = 0;
                } else if !mic_48k_buf.is_empty() {
                    let mic_frames = mic_48k_buf.len() / 2;

                    if !sys_48k_buf.is_empty() {
                        // Both have data — synchronize and write together
                        let frames = mic_frames.min(sys_48k_buf.len() / 2);
                        let sample_count = frames * 2;
                        let mic_slice = mic_48k_buf[..sample_count].to_vec();
                        let sys_slice = sys_48k_buf[..sample_count].to_vec();
                        multi_writer.write_frames(&mic_slice, &sys_slice)?;
                        mic_48k_buf.drain(..sample_count);
                        sys_48k_buf.drain(..sample_count);
                        sys_stall_frames = 0;
                    } else {
                        // No sys audio — count stall frames
                        sys_stall_frames += mic_frames as u64;

                        // After ~200ms of stall (9600 frames @ 48kHz), pad sys with silence
                        if sys_stall_frames > 9600 || !has_sys_source {
                            let pad = vec![0.0f32; mic_48k_buf.len()];
                            multi_writer.write_frames(&mic_48k_buf, &pad)?;
                            mic_48k_buf.clear();
                            sys_stall_frames = 0;
                        }
                    }
                } else if !sys_48k_buf.is_empty() && mic_48k_buf.is_empty() {
                    // Sys has data, mic doesn't — pad mic with silence
                    if sys_48k_buf.len() > 9600 {
                        let pad = vec![0.0f32; sys_48k_buf.len()];
                        multi_writer.write_frames(&pad, &sys_48k_buf)?;
                        sys_48k_buf.clear();
                    }
                }

                // ── VU meters every 40ms ───────────────────────────────────
                if last_meter_update.elapsed() >= Duration::from_millis(40) {
                    let (m_norm, m_db) = compute_level(&mic_level_samples);
                    let (s_norm, s_db) = compute_level(&sys_level_samples);
                    mic_level_samples.clear();
                    sys_level_samples.clear();

                    *levels_clone.lock() = AudioLevels {
                        mic: m_norm,
                        system: s_norm,
                        mic_db: m_db,
                        system_db: s_db,
                    };
                    last_meter_update = Instant::now();
                }

                thread::sleep(Duration::from_millis(10));
            }

            // ── Cleanup ────────────────────────────────────────────────────
            #[cfg(target_os = "macos")]
            if let Some(handle) = sck_handle {
                *SCK_SENDER.lock() = None;
                unsafe { crate::audio::sck_macos::macos_sck::sck_stop_audio_capture(handle) };
                println!("[AudioEngine] ScreenCaptureKit stopped.");
            }

            // Drain remaining packets
            while let Ok(packet) = mic_rx.try_recv() {
                mic_resampler.process(&packet, &mut mic_48k_buf);
            }
            while let Ok(packet) = sys_rx.try_recv() {
                sys_resampler.process(&packet, &mut sys_48k_buf);
            }

            // Equalize lengths
            let max_len = mic_48k_buf.len().max(sys_48k_buf.len());
            if max_len > 0 {
                mic_48k_buf.resize(max_len, 0.0);
                sys_48k_buf.resize(max_len, 0.0);
                multi_writer.write_frames(&mic_48k_buf, &sys_48k_buf)?;
            }

            multi_writer.finish()?;
            *levels_clone.lock() = AudioLevels::default();
            is_recording_flag.store(false, Ordering::SeqCst);
            is_paused_flag.store(false, Ordering::SeqCst);
            Ok(())
        });

        *self.active_session.lock() = Some(ActiveSession {
            start_time: Instant::now(),
            session_dir,
            mixed_file: mixed_path,
            mic_file: mic_path,
            system_file: sys_path,
            format: opts.format,
            track_mode: opts.track_mode,
            worker_handle: Some(worker_handle),
            stop_signal,
        });

        self.is_recording.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn stop(&self) -> Result<RecordingResult, String> {
        if !self.is_recording.load(Ordering::SeqCst) {
            return Err("No active recording session".to_string());
        }

        let mut session_opt = self.active_session.lock();
        let mut session = session_opt.take().ok_or_else(|| "Session missing".to_string())?;

        session.stop_signal.store(true, Ordering::SeqCst);

        if let Some(handle) = session.worker_handle.take() {
            match handle.join() {
                Ok(res) => res?,
                Err(_) => return Err("Recording worker thread panicked".to_string()),
            }
        }

        self.is_recording.store(false, Ordering::SeqCst);
        self.is_paused.store(false, Ordering::SeqCst);
        let duration = session.start_time.elapsed().as_secs_f64();

        // Resume monitoring after stop
        // (called from outside via start_monitoring after stop)

        Ok(RecordingResult {
            session_dir: session.session_dir.to_string_lossy().to_string(),
            mixed_file: session.mixed_file.map(|p| p.to_string_lossy().to_string()),
            mic_file: session.mic_file.map(|p| p.to_string_lossy().to_string()),
            system_file: session.system_file.map(|p| p.to_string_lossy().to_string()),
            duration_seconds: duration,
            format: session.format,
            track_mode: session.track_mode,
        })
    }
}

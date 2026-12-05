use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use serde::Serialize;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Default, Clone)]
pub struct AudioState(Arc<Mutex<Inner>>);
#[derive(Default)]
struct Inner {
    active: Option<Session>,
    installing_update: bool,
    last: Option<PathBuf>,
}
struct Session {
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<Result<Recorded, String>>,
}
struct Recorded {
    path: PathBuf,
    duration_ms: u64,
}
#[derive(Serialize)]
pub struct Devices {
    inputs: Vec<String>,
    default_input: Option<String>,
    system_capture: bool,
}
#[derive(Serialize)]
pub struct RecordingResult {
    path: String,
    duration_ms: u64,
}

pub fn is_recording(state: &AudioState) -> bool {
    // A busy lock covers recording startup and WAV finalization as well as
    // other audio operations. Fail closed without blocking the UI event loop.
    state
        .0
        .try_lock()
        .map(|inner| inner.active.is_some())
        .unwrap_or(true)
}

pub fn begin_update(state: &AudioState) -> Result<(), String> {
    let message = || "Завершите запись или диктовку перед обновлением.".to_owned();
    let mut inner = state.0.try_lock().map_err(|_| message())?;
    if inner.active.is_some() {
        return Err(message());
    }
    inner.installing_update = true;
    Ok(())
}

pub fn end_update(state: &AudioState) {
    if let Ok(mut inner) = state.0.lock() {
        inner.installing_update = false;
    }
}

#[tauri::command]
pub fn audio_devices() -> Result<Devices, String> {
    let host = cpal::default_host();
    let default_input = host.default_input_device().and_then(|d| d.name().ok());
    let inputs = host
        .input_devices()
        .map_err(|e| e.to_string())?
        .filter_map(|d| d.name().ok())
        .collect();
    Ok(Devices {
        inputs,
        default_input,
        system_capture: cfg!(any(target_os = "macos", target_os = "windows")),
    })
}

#[tauri::command]
pub async fn start_recording(
    state: tauri::State<'_, AudioState>,
    mode: String,
    device: Option<String>,
) -> Result<(), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || start_recording_blocking(&state, mode, device))
        .await
        .map_err(|e| e.to_string())?
}
fn start_recording_blocking(
    state: &AudioState,
    mode: String,
    device: Option<String>,
) -> Result<(), String> {
    if mode != "dictation" && mode != "meeting" {
        return Err("Unknown recording mode".into());
    }
    let mut inner = state.0.lock().map_err(|e| e.to_string())?;
    if inner.installing_update {
        return Err("Подождите завершения обновления.".into());
    }
    if inner.active.is_some() {
        return Err("A recording is already active".into());
    }
    let meeting = mode == "meeting";
    let (stop_tx, stop_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let handle = thread::spawn(move || capture(meeting, device, stop_rx, ready_tx));
    match ready_rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(())) => {
            inner.active = Some(Session {
                stop: stop_tx,
                thread: handle,
            });
            Ok(())
        }
        Ok(Err(e)) => {
            let _ = handle.join();
            Err(e)
        }
        Err(e) => {
            let _ = stop_tx.send(());
            drop(handle);
            Err(format!("Recording startup failed: {e}"))
        }
    }
}
#[tauri::command]
pub async fn stop_recording(
    state: tauri::State<'_, AudioState>,
) -> Result<RecordingResult, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || stop_recording_blocking(&state))
        .await
        .map_err(|e| e.to_string())?
}
fn stop_recording_blocking(state: &AudioState) -> Result<RecordingResult, String> {
    let mut inner = state.0.lock().map_err(|e| e.to_string())?;
    let session = inner.active.take().ok_or("No active recording")?;
    let _ = session.stop.send(());
    let recorded = session
        .thread
        .join()
        .map_err(|_| "Recording thread failed".to_string())??;
    if let Some(old) = inner.last.replace(recorded.path.clone()) {
        let _ = std::fs::remove_file(old);
    }
    Ok(RecordingResult {
        path: recorded.path.to_string_lossy().into(),
        duration_ms: recorded.duration_ms,
    })
}
#[tauri::command]
pub async fn read_recording(
    state: tauri::State<'_, AudioState>,
) -> Result<tauri::ipc::Response, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || read_recording_blocking(&state))
        .await
        .map_err(|e| e.to_string())?
}
fn read_recording_blocking(state: &AudioState) -> Result<tauri::ipc::Response, String> {
    let mut inner = state.0.lock().map_err(|e| e.to_string())?;
    let path = inner.last.as_ref().ok_or("No completed recording")?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(path);
    inner.last = None;
    Ok(tauri::ipc::Response::new(bytes))
}
pub fn archive_recording(
    state: &AudioState,
    directory: &std::path::Path,
) -> Result<PathBuf, String> {
    let inner = state.0.lock().map_err(|e| e.to_string())?;
    let source = inner.last.as_ref().ok_or("No completed recording")?;
    let target = directory.join(format!("openspeek-{}.wav", uuid::Uuid::new_v4()));
    std::fs::copy(source, &target).map_err(|e| format!("Could not archive recording: {e}"))?;
    Ok(target)
}
#[tauri::command]
pub fn discard_recording(state: tauri::State<'_, AudioState>) -> Result<(), String> {
    let mut inner = state.0.lock().map_err(|e| e.to_string())?;
    if let Some(path) = inner.last.take() {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}
impl Drop for AudioState {
    fn drop(&mut self) {
        if Arc::strong_count(&self.0) != 1 {
            return;
        }
        if let Some(lock) = Arc::get_mut(&mut self.0) {
            if let Ok(inner) = lock.get_mut() {
                if let Some(s) = inner.active.take() {
                    let _ = s.stop.send(());
                    if let Ok(Ok(r)) = s.thread.join() {
                        let _ = std::fs::remove_file(r.path);
                    }
                }
                if let Some(p) = inner.last.take() {
                    let _ = std::fs::remove_file(p);
                }
            }
        }
    }
}

struct TrackFile {
    file: std::fs::File,
    path: PathBuf,
    error: Option<String>,
    next_frame: Option<u64>,
    clock_origin: Option<(f64, u64)>,
}
impl Drop for TrackFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
type Track = Arc<Mutex<TrackFile>>;
fn new_track() -> Result<Track, String> {
    let id = uuid::Uuid::new_v4();
    let path = std::env::temp_dir().join(format!("openspeek-track-{id}.pcm"));
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&path).map_err(|e| e.to_string())?;
    Ok(Arc::new(Mutex::new(TrackFile {
        file,
        path,
        error: None,
        next_frame: None,
        clock_origin: None,
    })))
}
fn save_samples(
    track: &Track,
    first_sample: impl FnOnce() -> usize,
    rate: u32,
    samples: &[f32],
    timestamp: Option<f64>,
) {
    let count = samples.len() as u64 * 48000 / rate as u64;
    if count == 0 {
        return;
    }
    let mut bytes = Vec::with_capacity(count as usize * 2);
    for n in 0..count {
        let i = (n * rate as u64 / 48000) as usize;
        let sample = (samples[i].clamp(-1.0, 1.0) * 32767.0) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    if let Ok(mut t) = track.lock() {
        if t.error.is_none() {
            // Use callback arrival only for the initial alignment. On a timestamped
            // stream, retain gaps in the media timeline without overwriting PCM.
            let next = t
                .next_frame
                .unwrap_or_else(|| first_sample() as u64 * 48000 / rate as u64);
            let mut offset = next;
            if let Some(timestamp) = timestamp.filter(|value| value.is_finite()) {
                let (origin, frame) = *t.clock_origin.get_or_insert((timestamp, next));
                let scheduled =
                    frame.saturating_add(((timestamp - origin) * 48000.0).round() as u64);
                // Ignore sub-millisecond timestamp rounding at packet boundaries.
                if scheduled > next.saturating_add(48) {
                    offset = scheduled;
                }
            }
            let result = if t.next_frame == Some(offset) {
                t.file.write_all(&bytes)
            } else {
                t.file
                    .seek(SeekFrom::Start(offset * 2))
                    .and_then(|_| t.file.write_all(&bytes))
            };
            if let Err(e) = result {
                t.error = Some(format!("Could not write audio: {e}"));
            } else {
                t.next_frame = Some(offset + count);
            }
        }
    }
}
fn collect(
    track: &Track,
    start: Instant,
    rate: u32,
    channels: usize,
    samples: impl Iterator<Item = f32>,
) {
    let data: Vec<f32> = samples.collect();
    let frames = data.len() / channels;
    let first_sample =
        || ((start.elapsed().as_secs_f64() * rate as f64) as usize).saturating_sub(frames);
    let mono: Vec<f32> = data
        .chunks_exact(channels)
        .map(|f| f.iter().sum::<f32>() / channels as f32)
        .collect();
    save_samples(track, first_sample, rate, &mono, None);
}
fn input_stream(
    device: &cpal::Device,
    track: Track,
    start: Instant,
    output_device: bool,
) -> Result<(cpal::Stream, u32), String> {
    let supported = if output_device {
        device.default_output_config()
    } else {
        device.default_input_config()
    }
    .map_err(|e| e.to_string())?;
    let rate = supported.sample_rate().0;
    let channels = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.clone().into();
    let error_track = track.clone();
    let error = move |e| {
        if let Ok(mut t) = error_track.lock() {
            t.error = Some(format!("Audio stream failed: {e}"));
        }
    };
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |v: &[f32], _| collect(&track, start, rate, channels, v.iter().copied()),
            error,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |v: &[i16], _| {
                collect(
                    &track,
                    start,
                    rate,
                    channels,
                    v.iter().map(|x| *x as f32 / 32768.0),
                )
            },
            error,
            None,
        ),
        cpal::SampleFormat::U16 => device.build_input_stream(
            &config,
            move |v: &[u16], _| {
                collect(
                    &track,
                    start,
                    rate,
                    channels,
                    v.iter().map(|x| (*x as f32 - 32768.0) / 32768.0),
                )
            },
            error,
            None,
        ),
        f => return Err(format!("Unsupported audio sample format: {f:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rate))
}
fn capture(
    meeting: bool,
    device_name: Option<String>,
    stop: mpsc::Receiver<()>,
    ready: mpsc::SyncSender<Result<(), String>>,
) -> Result<Recorded, String> {
    let result = capture_inner(meeting, device_name, stop, &ready);
    if let Err(ref e) = result {
        let _ = ready.try_send(Err(e.clone()));
    }
    result
}
fn capture_inner(
    meeting: bool,
    device_name: Option<String>,
    stop: mpsc::Receiver<()>,
    ready: &mpsc::SyncSender<Result<(), String>>,
) -> Result<Recorded, String> {
    let host = cpal::default_host();
    let mic = match device_name {
        Some(name) => host
            .input_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.name().ok().as_deref() == Some(&name))
            .ok_or("Microphone not found")?,
        None => host
            .default_input_device()
            .ok_or("No microphone available")?,
    };
    let start = Instant::now();
    let microphone = new_track()?;
    let system = new_track()?;
    let (mic_stream, _mic_rate) = input_stream(&mic, microphone.clone(), start, false)?;
    #[cfg(target_os = "windows")]
    let (system_stream, _system_rate) = if meeting {
        let d = host
            .default_output_device()
            .ok_or("No output device for loopback")?;
        let (s, r) = input_stream(&d, system.clone(), start, true)?;
        (Some(s), r)
    } else {
        (None, 48000)
    };
    #[cfg(target_os = "macos")]
    let (system_stream, _system_rate) = if meeting {
        (Some(mac_system::start(system.clone(), start)?), 48000)
    } else {
        (None, 48000)
    };
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (system_stream, _system_rate): (Option<()>, u32) = if meeting {
        return Err("System audio capture is unsupported on this platform".into());
    } else {
        (None, 48000)
    };
    ready.send(Ok(())).map_err(|e| e.to_string())?;
    let _ = stop.recv();
    let duration = start.elapsed();
    drop(mic_stream);
    #[cfg(target_os = "macos")]
    if let Some(s) = system_stream {
        s.stop_capture().map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "macos"))]
    drop(system_stream);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let path = std::env::temp_dir().join(format!("openspeek-{nanos}.wav"));
    let frames = (duration.as_secs_f64() * 48000.0).ceil() as usize;
    let mut mic = microphone.lock().map_err(|e| e.to_string())?;
    let mut sys = system.lock().map_err(|e| e.to_string())?;
    if let Some(e) = mic.error.as_ref().or(sys.error.as_ref()) {
        return Err(e.clone());
    }
    mic.file
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    sys.file
        .seek(SeekFrom::Start(0))
        .map_err(|e| e.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let wav_file = options.open(&path).map_err(|e| e.to_string())?;
    let mut writer = hound::WavWriter::new(
        std::io::BufWriter::new(wav_file),
        hound::WavSpec {
            channels: if meeting { 2 } else { 1 },
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|e| e.to_string())?;
    let mut mb = [0u8; 8192];
    let mut sb = [0u8; 8192];
    let mut remaining = frames;
    while remaining > 0 {
        let count = remaining.min(mb.len() / 2);
        mb.fill(0);
        sb.fill(0);
        let _ = mic
            .file
            .read(&mut mb[..count * 2])
            .map_err(|e| e.to_string())?;
        if meeting {
            let _ = sys
                .file
                .read(&mut sb[..count * 2])
                .map_err(|e| e.to_string())?;
        }
        for i in 0..count {
            writer
                .write_sample(i16::from_le_bytes([mb[i * 2], mb[i * 2 + 1]]))
                .map_err(|e| e.to_string())?;
            if meeting {
                writer
                    .write_sample(i16::from_le_bytes([sb[i * 2], sb[i * 2 + 1]]))
                    .map_err(|e| e.to_string())?;
            }
        }
        remaining -= count;
    }
    writer.finalize().map_err(|e| e.to_string())?;
    Ok(Recorded {
        path,
        duration_ms: duration.as_millis() as u64,
    })
}
#[cfg(target_os = "macos")]
mod mac_system {
    use super::*;
    use screencapturekit::prelude::*;
    pub fn start(track: Track, start: Instant) -> Result<SCStream, String> {
        let content = SCShareableContent::get()
            .map_err(|e| format!("Screen recording permission or display unavailable: {e}"))?;
        let display = content
            .displays()
            .into_iter()
            .next()
            .ok_or("No display available for system audio capture")?;
        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&[])
            .build();
        let config = SCStreamConfiguration::new()
            .with_width(2)
            .with_height(2)
            .with_captures_audio(true)
            .with_sample_rate(48000)
            .with_channel_count(2);
        let mut stream = SCStream::new(&filter, &config);
        stream.add_output_handler(
            move |sample: CMSampleBuffer, _: SCStreamOutputType| {
                if let Some(list) = sample.audio_buffer_list() {
                    let buffers: Vec<_> = list.iter().collect();
                    if buffers.is_empty() {
                        return;
                    }
                    let mut mono = Vec::new();
                    if buffers.len() == 1 {
                        let values: Vec<f32> = buffers[0]
                            .data()
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|b| f32::from_ne_bytes(*b))
                            .collect();
                        mono.extend(
                            values
                                .chunks(2)
                                .map(|v| v.iter().sum::<f32>() / v.len() as f32),
                        );
                    } else {
                        let channels: Vec<Vec<f32>> = buffers
                            .iter()
                            .map(|b| {
                                b.data()
                                    .as_chunks::<4>()
                                    .0
                                    .iter()
                                    .map(|v| f32::from_ne_bytes(*v))
                                    .collect()
                            })
                            .collect();
                        for i in 0..channels.iter().map(Vec::len).min().unwrap_or(0) {
                            mono.push(
                                channels.iter().map(|c| c[i]).sum::<f32>() / channels.len() as f32,
                            );
                        }
                    }
                    let first_sample = || {
                        ((start.elapsed().as_secs_f64() * 48000.0) as usize)
                            .saturating_sub(mono.len())
                    };
                    save_samples(
                        &track,
                        first_sample,
                        48000,
                        &mono,
                        sample.presentation_timestamp().as_seconds(),
                    );
                }
            },
            SCStreamOutputType::Audio,
        );
        stream
            .start_capture()
            .map_err(|e| format!("Could not start system audio capture: {e}"))?;
        Ok(stream)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lifecycle_guard_treats_busy_audio_state_as_recording() {
        let state = AudioState::default();
        assert!(!is_recording(&state));
        let guard = state.0.lock().unwrap();
        assert!(is_recording(&state));
        drop(guard);
        assert!(!is_recording(&state));
    }

    #[test]
    fn separate_tracks_and_wav_channels() {
        let mic = new_track().unwrap();
        let system = new_track().unwrap();
        save_samples(&mic, || 0, 48000, &[0.5, -0.5], None);
        save_samples(&system, || 0, 48000, &[-0.25, 0.25], None);
        let mut m = [0; 4];
        let mut s = [0; 4];
        for (track, bytes) in [(&mic, &mut m), (&system, &mut s)] {
            let mut t = track.lock().unwrap();
            t.file.seek(SeekFrom::Start(0)).unwrap();
            t.file.read_exact(bytes).unwrap();
        }
        let path =
            std::env::temp_dir().join(format!("openspeek-test-{}.wav", uuid::Uuid::new_v4()));
        let mut wav = hound::WavWriter::create(
            &path,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..2 {
            wav.write_sample(i16::from_le_bytes([m[i * 2], m[i * 2 + 1]]))
                .unwrap();
            wav.write_sample(i16::from_le_bytes([s[i * 2], s[i * 2 + 1]]))
                .unwrap();
        }
        wav.finalize().unwrap();
        let mut reader = hound::WavReader::open(&path).unwrap();
        assert_eq!(reader.spec().channels, 2);
        assert_eq!(reader.spec().sample_rate, 48000);
        assert_eq!(
            reader
                .samples::<i16>()
                .collect::<Result<Vec<_>, _>>()
                .unwrap(),
            vec![16383, -8191, -16383, 8191]
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn callback_jitter_does_not_insert_silence_or_overwrite_audio() {
        let track = new_track().unwrap();
        save_samples(&track, || 2, 48000, &[0.5, -0.5], None);
        save_samples(&track, || 20, 48000, &[0.25, -0.25], None);
        save_samples(&track, || 1, 48000, &[1.0, -1.0], None);
        let mut track = track.lock().unwrap();
        let mut bytes = Vec::new();
        track.file.rewind().unwrap();
        track.file.read_to_end(&mut bytes).unwrap();
        let samples: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        assert_eq!(samples, [0, 0, 16383, -16383, 8191, -8191, 32767, -32767]);
    }

    #[test]
    fn media_timestamps_keep_real_gaps_in_system_audio() {
        let track = new_track().unwrap();
        save_samples(&track, || 3, 48000, &[0.5; 48], Some(120.0));
        save_samples(&track, || 900, 48000, &[0.25; 48], Some(120.01));
        let mut track = track.lock().unwrap();
        let mut bytes = Vec::new();
        track.file.rewind().unwrap();
        track.file.read_to_end(&mut bytes).unwrap();
        let samples: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        assert_eq!(&samples[3..51], &[16383; 48]);
        assert_eq!(&samples[51..483], &[0; 432]);
        assert_eq!(&samples[483..], &[8191; 48]);
    }
}

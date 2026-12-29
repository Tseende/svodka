mod journal;
mod long_call;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use journal::Journal;
use serde::Serialize;
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Default, Clone)]
pub struct AudioState(Arc<SharedState>);
#[derive(Default)]
struct SharedState {
    inner: Mutex<Inner>,
    dictation_enabled: AtomicBool,
    recovery_failed: AtomicBool,
    draft_store: Mutex<Option<Arc<crate::store::Store>>>,
}
#[derive(Default)]
struct Inner {
    active: Option<Session>,
    finalizing: bool,
    installing_update: bool,
    last_dictation: Option<FinishedRecording>,
}
type FinishedRecording = (uuid::Uuid, Arc<tempfile::NamedTempFile>);

struct Session {
    meeting: bool,
    journal: Option<Arc<Journal>>,
    call_preferences: CallPreferences,
    stop: mpsc::Sender<()>,
    thread: thread::JoinHandle<Result<Recorded, String>>,
    clock: SharedCaptureClock,
}
type SharedCaptureClock = Arc<Mutex<CaptureClock>>;
type CaptureReady = (bool, SharedCaptureClock);

struct CaptureClock {
    start: Instant,
    paused_at: Option<Instant>,
    pause_duration: Duration,
    resumed_at: Option<Instant>,
    levels: [Option<(Instant, f32)>; 2],
}

impl CaptureClock {
    fn new(start: Instant) -> Self {
        Self {
            start,
            paused_at: None,
            pause_duration: Duration::ZERO,
            resumed_at: None,
            levels: [None; 2],
        }
    }

    fn elapsed(&self, now: Instant) -> Duration {
        self.paused_at
            .unwrap_or(now)
            .saturating_duration_since(self.start)
            .saturating_sub(self.pause_duration)
    }

    fn set_paused(&mut self, paused: bool, now: Instant) {
        match (self.paused_at, paused) {
            (None, true) => {
                self.paused_at = Some(now);
                self.levels = [None; 2];
            }
            (Some(start), false) => {
                self.pause_duration += now.saturating_duration_since(start);
                self.paused_at = None;
                self.resumed_at = Some(now);
            }
            _ => {}
        }
    }

    fn status(&self, now: Instant) -> RecordingStatus {
        let level = self
            .levels
            .iter()
            .flatten()
            .filter(|(at, _)| now.saturating_duration_since(*at) <= Duration::from_millis(150))
            .map(|(_, level)| *level)
            .fold(0.0, f32::max);
        RecordingStatus {
            elapsed_ms: self.elapsed(now).as_millis() as u64,
            paused: self.paused_at.is_some(),
            level,
        }
    }
}
const DEFAULT_CALL_PARTICIPANTS: u16 = 2;
const MIXED_LAYOUT: &str = "mixed";
const SEPARATE_LAYOUT: &str = "rm_left_employee_right";

#[derive(Clone, Copy)]
struct CallPreferences {
    participant_count: u16,
    layout: Option<&'static str>,
}

impl CallPreferences {
    fn new(participant_count: Option<i64>, layout: Option<&str>) -> Self {
        Self {
            participant_count: participant_count
                .filter(|n| (1..=100).contains(n))
                .map_or(DEFAULT_CALL_PARTICIPANTS, |n| n as u16),
            layout: match layout {
                Some(MIXED_LAYOUT) => Some(MIXED_LAYOUT),
                Some(SEPARATE_LAYOUT) => Some(SEPARATE_LAYOUT),
                _ => None,
            },
        }
    }

    fn capture_context(self, channels: u16, system_audio_present: bool) -> CaptureContext {
        let speaker_layout = if channels < 2 {
            MIXED_LAYOUT
        } else {
            self.layout
                .unwrap_or(if system_audio_present || self.participant_count >= 3 {
                    SEPARATE_LAYOUT
                } else {
                    MIXED_LAYOUT
                })
        };
        CaptureContext {
            channels,
            system_audio_present,
            participant_count: self.participant_count,
            speaker_layout,
        }
    }
}

pub(crate) struct CaptureContext {
    pub(crate) channels: u16,
    pub(crate) system_audio_present: bool,
    pub(crate) participant_count: u16,
    pub(crate) speaker_layout: &'static str,
}

// Single short recordings keep their existing lifecycle. Large meetings render
// one bounded WAV at a time; the durable PCM is retained until all parts commit.
enum RecordingFile {
    Single(tempfile::NamedTempFile),
    Split(Vec<long_call::Part>),
}
struct Recorded {
    file: RecordingFile,
    duration_ms: u64,
    partial: bool,
    channels: u16,
    system_audio_present: bool,
}
#[derive(Serialize)]
pub struct Devices {
    inputs: Vec<String>,
    default_input: Option<String>,
    system_capture: bool,
}
#[derive(Serialize)]
pub struct RecordingStarted {
    system_capture: bool,
}
#[derive(Serialize)]
pub struct RecordingStatus {
    elapsed_ms: u64,
    paused: bool,
    level: f32,
}
#[derive(Serialize)]
pub struct RecordingResult {
    recording_id: String,
    part_count: usize,
    part_ids: Vec<String>,
    duration_ms: u64,
    partial: bool,
    capture_channels: u16,
    system_audio_present: bool,
}

impl AudioState {
    /// Installed when the authenticated local backend is initialized.
    pub(crate) fn set_draft_store(&self, store: Arc<crate::store::Store>) -> Result<(), String> {
        let mut current = self.0.draft_store.lock().map_err(|e| e.to_string())?;
        if current.is_none() {
            self.0
                .recovery_failed
                .store(journal::restore(&store)? > 0, Ordering::Release);
        }
        *current = Some(store);
        Ok(())
    }
    pub(crate) fn recovery_failed(&self) -> bool {
        self.0.recovery_failed.load(Ordering::Acquire)
    }
    fn draft_store(&self) -> Result<Option<Arc<crate::store::Store>>, String> {
        Ok(self
            .0
            .draft_store
            .lock()
            .map_err(|e| e.to_string())?
            .clone())
    }
}
pub fn is_recording(state: &AudioState) -> bool {
    // A busy lock covers recording startup and other audio operations. Fail closed without blocking the UI event loop.
    state
        .0
        .inner
        .try_lock()
        .map(|inner| inner.active.is_some() || inner.finalizing)
        .unwrap_or(true)
}

pub fn dictation_enabled(state: &AudioState) -> bool {
    state.0.dictation_enabled.load(Ordering::Acquire)
}

pub fn set_dictation_enabled(state: &AudioState, enabled: bool) {
    state.0.dictation_enabled.store(enabled, Ordering::Release);
}

pub fn configure_dictation(
    state: &AudioState,
    enabled: bool,
    apply: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    // Keep dictation startup from racing with a change that would remove its stop shortcut.
    let _guard = if !enabled && dictation_enabled(state) {
        let message = || "Завершите диктовку, прежде чем её отключить.".to_owned();
        let inner = state.0.inner.try_lock().map_err(|_| message())?;
        if inner
            .active
            .as_ref()
            .is_some_and(|session| !session.meeting)
        {
            return Err(message());
        }
        Some(inner)
    } else {
        None
    };
    apply()?;
    set_dictation_enabled(state, enabled);
    Ok(())
}

pub fn begin_update(state: &AudioState) -> Result<(), String> {
    let message = || "Завершите запись или диктовку перед обновлением.".to_owned();
    let mut inner = state.0.inner.try_lock().map_err(|_| message())?;
    if inner.active.is_some() || inner.finalizing {
        return Err(message());
    }
    inner.installing_update = true;
    Ok(())
}

pub fn end_update(state: &AudioState) {
    if let Ok(mut inner) = state.0.inner.lock() {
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
    participant_count: Option<i64>,
    speaker_layout: Option<String>,
) -> Result<RecordingStarted, String> {
    let state = state.inner().clone();
    let preferences = CallPreferences::new(participant_count, speaker_layout.as_deref());
    tauri::async_runtime::spawn_blocking(move || {
        start_recording_blocking(&state, mode, device, preferences)
    })
    .await
    .map_err(|e| e.to_string())?
}
fn start_recording_blocking(
    state: &AudioState,
    mode: String,
    device: Option<String>,
    call_preferences: CallPreferences,
) -> Result<RecordingStarted, String> {
    if mode != "dictation" && mode != "meeting" {
        return Err("Unknown recording mode".into());
    }
    let mut inner = state.0.inner.lock().map_err(|e| e.to_string())?;
    if mode == "dictation" && !dictation_enabled(state) {
        return Err("Диктовка выключена.".into());
    }
    if inner.installing_update {
        return Err("Подождите завершения обновления.".into());
    }
    if inner.active.is_some() || inner.finalizing {
        return Err("A recording is already active".into());
    }
    let meeting = mode == "meeting";
    let (stop_tx, stop_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let capture_files = if meeting {
        let store = state
            .draft_store()?
            .ok_or("Хранилище записей недоступно.")?;
        let journal = Arc::new(Journal::begin(&store, call_preferences)?);
        Some((journal, store))
    } else {
        None
    };
    let journal = capture_files.as_ref().map(|(journal, _)| journal.clone());
    let handle = thread::spawn(move || capture(capture_files, device, stop_rx, ready_tx));
    match ready_rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok((system_capture, clock))) => {
            inner.active = Some(Session {
                meeting,
                journal,
                call_preferences,
                stop: stop_tx,
                thread: handle,
                clock,
            });
            Ok(RecordingStarted { system_capture })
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
fn with_call_clock<T>(
    state: &AudioState,
    action: impl FnOnce(&mut CaptureClock) -> T,
) -> Result<T, String> {
    let inner = state.0.inner.try_lock().map_err(|e| e.to_string())?;
    let session = inner
        .active
        .as_ref()
        .filter(|session| session.meeting)
        .ok_or("Нет активной записи звонка.")?;
    let mut clock = session.clock.lock().map_err(|e| e.to_string())?;
    Ok(action(&mut clock))
}

#[tauri::command]
pub fn call_recording_status(
    state: tauri::State<'_, AudioState>,
) -> Result<RecordingStatus, String> {
    with_call_clock(&state, |clock| clock.status(Instant::now()))
}

#[tauri::command]
pub fn set_call_recording_paused(
    state: tauri::State<'_, AudioState>,
    paused: bool,
) -> Result<RecordingStatus, String> {
    with_call_clock(&state, |clock| {
        let now = Instant::now();
        clock.set_paused(paused, now);
        clock.status(now)
    })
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
    let session = {
        let mut inner = state.0.inner.lock().map_err(|e| e.to_string())?;
        let session = inner.active.take().ok_or("No active recording")?;
        inner.finalizing = true;
        session
    };
    let _ = session.stop.send(());
    let captured = session.thread.join();
    // Do not block status polling on a potentially large disk copy.
    // Keep the finalizing flag set until the durable recording is committed.
    let result = captured
        .map_err(|_| "Recording thread failed".to_owned())
        .and_then(|r| r)
        .map_err(|error| session.journal.as_ref().map_or(error, |j| j.failure()))
        .and_then(|recorded| {
            finish_capture(
                state,
                session
                    .journal
                    .as_deref()
                    .map(|j| (j, session.call_preferences)),
                recorded,
            )
        });
    state.0.inner.lock().map_err(|e| e.to_string())?.finalizing = false;
    result
}
fn finish_capture(
    state: &AudioState,
    capture: Option<(&Journal, CallPreferences)>,
    recorded: Recorded,
) -> Result<RecordingResult, String> {
    let part_ids = if let Some((journal, preferences)) = capture {
        let store = state.draft_store()?.ok_or_else(|| journal.failure())?;
        journal
            .publish_recorded(
                &store,
                recorded.file,
                recorded.duration_ms,
                recorded.partial,
                preferences,
                recorded.system_audio_present,
            )
            .map_err(|_| journal.failure())?
    } else {
        let RecordingFile::Single(file) = recorded.file else {
            return Err("Invalid dictation capture".into());
        };
        let id = uuid::Uuid::new_v4();
        state
            .0
            .inner
            .lock()
            .map_err(|e| e.to_string())?
            .last_dictation = Some((id, Arc::new(file)));
        vec![id.to_string()]
    };
    Ok(RecordingResult {
        recording_id: part_ids[0].clone(),
        part_count: part_ids.len(),
        part_ids,
        duration_ms: recorded.duration_ms,
        partial: recorded.partial,
        capture_channels: recorded.channels,
        system_audio_present: recorded.system_audio_present,
    })
}
pub fn finished_recording(
    state: &AudioState,
    id: &str,
) -> Result<Option<Arc<tempfile::NamedTempFile>>, String> {
    let inner = state.0.inner.lock().map_err(|error| error.to_string())?;
    Ok(inner
        .last_dictation
        .iter()
        .find(|(current, _)| uuid::Uuid::parse_str(id) == Ok(*current))
        .map(|(_, file)| file.clone()))
}
pub fn archive_recording(
    state: &AudioState,
    id: &str,
    directory: &std::path::Path,
) -> Result<PathBuf, String> {
    let mut source = if let Some(path) = state
        .draft_store()?
        .map(|s| s.draft_audio_path(id))
        .transpose()
        .map_err(|e| e.to_string())?
        .flatten()
    {
        std::fs::File::open(path).map_err(|e| e.to_string())?
    } else {
        finished_recording(state, id)?
            .ok_or("No completed recording")?
            .reopen()
            .map_err(|e| e.to_string())?
    };
    let target = directory.join(format!("openspeek-{}.wav", uuid::Uuid::new_v4()));
    let mut copy = || -> std::io::Result<()> {
        let mut staging = tempfile::NamedTempFile::new_in(directory)?;
        std::io::copy(&mut source, staging.as_file_mut())?;
        staging.as_file().sync_all()?;
        staging.persist_noclobber(&target)?;
        Ok(())
    };
    copy().map_err(|error| format!("Could not archive recording: {error}"))?;
    Ok(target)
}
#[tauri::command]
pub fn discard_recording(
    state: tauri::State<'_, AudioState>,
    recording_id: String,
) -> Result<(), String> {
    let mut inner = state.0.inner.lock().map_err(|e| e.to_string())?;
    // Existing UI also releases audio after processing. Only explicit authenticated
    // draft deletion is allowed to destroy a durable call or its partial transcript.
    if inner
        .last_dictation
        .as_ref()
        .is_some_and(|(id, _)| uuid::Uuid::parse_str(&recording_id) == Ok(*id))
    {
        inner.last_dictation = None;
    }
    Ok(())
}
impl Drop for AudioState {
    fn drop(&mut self) {
        if Arc::strong_count(&self.0) != 1 {
            return;
        }
        if let Some(lock) = Arc::get_mut(&mut self.0) {
            if let Ok(inner) = lock.inner.get_mut() {
                if let Some(s) = inner.active.take() {
                    let _ = s.stop.send(());
                    let _ = s.thread.join();
                }
            }
        }
    }
}

struct TrackFile {
    file: std::fs::File,
    temporary_path: Option<PathBuf>,
    error: Option<String>,
    next_frame: Option<u64>,
    clock_origin: Option<(f64, u64)>,
    resample_phase: u64,
}
impl Drop for TrackFile {
    fn drop(&mut self) {
        if let Some(path) = &self.temporary_path {
            let _ = std::fs::remove_file(path);
        }
    }
}
type Track = Arc<Mutex<TrackFile>>;
fn new_track() -> Result<Track, String> {
    let id = uuid::Uuid::new_v4();
    let path = std::env::temp_dir().join(format!("openspeek-track-{id}.pcm"));
    open_track(path, true)
}
fn open_track(path: PathBuf, temporary: bool) -> Result<Track, String> {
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
        temporary_path: temporary.then_some(path),
        error: None,
        next_frame: None,
        clock_origin: None,
        resample_phase: 0,
    })))
}
fn save_samples(
    track: &Track,
    first_sample: impl FnOnce() -> usize,
    rate: u32,
    samples: &[f32],
    timestamp: Option<f64>,
    dropped_frames: u64,
) {
    if let Ok(mut t) = track.lock() {
        let rate = u64::from(rate);
        let skipped = t.resample_phase + dropped_frames * 48_000;
        let gap = skipped / rate;
        let mut phase = skipped % rate;
        let capacity = ((samples.len() as u64 * 48_000 + phase) / rate) as usize;
        let mut bytes = Vec::with_capacity(capacity * 2);
        for &sample in samples {
            phase += 48_000;
            let sample = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
            while phase >= rate {
                bytes.extend_from_slice(&sample.to_le_bytes());
                phase -= rate;
            }
        }
        t.resample_phase = phase;
        let count = (bytes.len() / 2) as u64;
        if count > 0 {
            // Use callback arrival only for the initial alignment. On a timestamped
            // stream, retain gaps in the media timeline without overwriting PCM.
            let next = t
                .next_frame
                .unwrap_or_else(|| first_sample() as u64 * 48000 / rate);
            let mut offset = next + gap;
            if let Some(timestamp) = timestamp.filter(|value| value.is_finite()) {
                let (origin, frame) = *t.clock_origin.get_or_insert((timestamp, next));
                let scheduled =
                    frame.saturating_add(((timestamp - origin) * 48000.0).round() as u64);
                // Ignore sub-millisecond timestamp rounding at packet boundaries.
                if scheduled > next.saturating_add(48) {
                    offset = scheduled;
                }
            }
            let result = if t.next_frame == Some(offset) && t.error.is_none() {
                t.file.write_all(&bytes)
            } else {
                t.file
                    .seek(SeekFrom::Start(offset * 2))
                    .and_then(|_| t.file.write_all(&bytes))
            };
            if let Err(e) = result {
                t.error = Some(format!("Could not write audio: {e}"));
            }
            t.next_frame = Some(offset + count);
        } else if let Some(next) = t.next_frame.as_mut() {
            *next += gap;
            let position = *next * 2;
            if gap > 0 {
                if let Err(e) = t.file.seek(SeekFrom::Start(position)) {
                    t.error = Some(format!("Could not seek audio: {e}"));
                }
            }
        }
    }
}

struct AudioPacket {
    first_sample: usize,
    dropped_frames: u64,
    rate: u32,
    samples: Vec<f32>,
    timestamp: Option<f64>,
    resumed_at: Option<Instant>,
}

#[derive(Clone)]
struct TrackInput {
    sender: mpsc::SyncSender<Option<AudioPacket>>,
    incomplete: Arc<AtomicBool>,
    timing: Option<(SharedCaptureClock, usize)>,
}

impl TrackInput {
    fn push(&self, packet: AudioPacket) -> bool {
        self.push_at(packet, Instant::now())
    }

    fn push_at(&self, mut packet: AudioPacket, now: Instant) -> bool {
        let mut clock = self.timing.as_ref().map(|(clock, channel)| {
            (
                clock.lock().unwrap_or_else(|error| error.into_inner()),
                *channel,
            )
        });
        if let Some((clock, channel)) = &mut clock {
            if clock.paused_at.is_some() {
                return true;
            }
            if let Some(resumed_at) = clock.resumed_at {
                // Discard the part of the callback buffer that predates resume.
                let keep = (now.saturating_duration_since(resumed_at).as_secs_f64()
                    * f64::from(packet.rate)) as usize;
                if keep == 0 {
                    return true;
                }
                let trim = packet.samples.len().saturating_sub(keep);
                packet.samples.drain(..trim);
                packet.first_sample = ((clock.elapsed(now).as_secs_f64() * f64::from(packet.rate))
                    as usize)
                    .saturating_sub(packet.samples.len());
                packet.timestamp = packet
                    .timestamp
                    .map(|time| time + trim as f64 / f64::from(packet.rate));
                packet.resumed_at = Some(resumed_at);
            }
            if !packet.samples.is_empty() {
                let energy = packet.samples.iter().map(|v| v * v).sum::<f32>();
                let rms = (energy / packet.samples.len() as f32).sqrt();
                clock.levels[*channel] = Some((now, (rms * 4.0).clamp(0.0, 1.0)));
            }
        }
        if self.sender.try_send(Some(packet)).is_err() {
            self.incomplete.store(true, Ordering::Relaxed);
            return false;
        }
        true
    }
}

fn track_writer(
    track: Track,
    timing: Option<(SharedCaptureClock, usize)>,
) -> (TrackInput, thread::JoinHandle<bool>) {
    let (sender, receiver) = mpsc::sync_channel::<Option<AudioPacket>>(128);
    let incomplete = Arc::new(AtomicBool::new(false));
    let input = TrackInput {
        sender,
        incomplete: incomplete.clone(),
        timing,
    };
    let writer = thread::spawn(move || {
        let mut resumed_at = None;
        while let Ok(Some(mut packet)) = receiver.recv() {
            if packet.resumed_at != resumed_at {
                resumed_at = packet.resumed_at;
                if let Ok(mut track) = track.lock() {
                    let frame = packet.first_sample as u64 * 48_000 / u64::from(packet.rate);
                    let next = frame.max(track.next_frame.unwrap_or(0));
                    if let Err(error) = track.file.seek(SeekFrom::Start(next * 2)) {
                        track.error = Some(format!("Could not seek audio: {error}"));
                    }
                    track.next_frame = Some(next);
                    track.clock_origin = None;
                    track.resample_phase = 0;
                    packet.dropped_frames = 0;
                }
            }
            save_samples(
                &track,
                || packet.first_sample,
                packet.rate,
                &packet.samples,
                packet.timestamp,
                packet.dropped_frames,
            );
        }
        incomplete.load(Ordering::Relaxed)
    });
    (input, writer)
}

fn collect(
    dropped_frames: &mut u64,
    track: &TrackInput,
    start: Instant,
    rate: u32,
    channels: usize,
    samples: impl Iterator<Item = f32>,
) {
    let data: Vec<f32> = samples.collect();
    let frames = data.len() / channels;
    let first_sample =
        ((start.elapsed().as_secs_f64() * rate as f64) as usize).saturating_sub(frames);
    let mono: Vec<f32> = data
        .chunks_exact(channels)
        .map(|f| f.iter().sum::<f32>() / channels as f32)
        .collect();
    if track.push(AudioPacket {
        first_sample,
        dropped_frames: *dropped_frames,
        rate,
        samples: mono,
        timestamp: None,
        resumed_at: None,
    }) {
        *dropped_frames = 0;
    } else {
        *dropped_frames += frames as u64;
    }
}
fn input_stream(
    device: &cpal::Device,
    track: TrackInput,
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
    let incomplete = track.incomplete.clone();
    let error = move |e| {
        incomplete.store(true, Ordering::Relaxed);
        log::warn!("Audio stream failed: {e}");
    };
    let mut dropped_frames = 0;
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &config,
            move |v: &[f32], _| {
                collect(
                    &mut dropped_frames,
                    &track,
                    start,
                    rate,
                    channels,
                    v.iter().copied(),
                )
            },
            error,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_input_stream(
            &config,
            move |v: &[i16], _| {
                collect(
                    &mut dropped_frames,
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
                    &mut dropped_frames,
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
type CaptureFiles = Option<(Arc<Journal>, Arc<crate::store::Store>)>;
fn capture(
    files: CaptureFiles,
    device_name: Option<String>,
    stop: mpsc::Receiver<()>,
    ready: mpsc::SyncSender<Result<CaptureReady, String>>,
) -> Result<Recorded, String> {
    let result = capture_inner(files, device_name, stop, &ready);
    if let Err(ref e) = result {
        let _ = ready.try_send(Err(e.clone()));
    }
    result
}
// Sync cloned handles away from real-time callbacks and writer locks.
fn sync_until_stopped(tracks: [&Track; 2], stop: mpsc::Receiver<()>) -> Result<(), String> {
    let clone_file = |track: &Track| {
        track
            .lock()
            .map_err(|e| e.to_string())?
            .file
            .try_clone()
            .map_err(|e| e.to_string())
    };
    let handles = [clone_file(tracks[0])?, clone_file(tracks[1])?];
    while matches!(
        stop.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ) {
        for (file, track) in handles.iter().zip(tracks) {
            if let Err(e) = file.sync_data() {
                track.lock().map_err(|e| e.to_string())?.error = Some(e.to_string());
            }
        }
    }
    Ok(())
}

fn capture_inner(
    files: CaptureFiles,
    device_name: Option<String>,
    stop: mpsc::Receiver<()>,
    ready: &mpsc::SyncSender<Result<CaptureReady, String>>,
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
    let meeting = files.is_some();
    let (microphone, system) = match &files {
        Some((journal, store)) => journal.tracks(store)?,
        None => (new_track()?, new_track()?),
    };
    let start = Instant::now();
    let clock = Arc::new(Mutex::new(CaptureClock::new(start)));
    let (mic_input, mic_writer) =
        track_writer(microphone.clone(), meeting.then(|| (clock.clone(), 0)));
    let (system_input, system_writer) =
        track_writer(system.clone(), meeting.then(|| (clock.clone(), 1)));
    let (mic_stream, _mic_rate) = input_stream(&mic, mic_input.clone(), start, false)?;
    #[cfg(target_os = "windows")]
    let system_capture = || {
        let device = host
            .default_output_device()
            .ok_or("No output device for loopback")?;
        input_stream(&device, system_input.clone(), start, true).map(|(stream, _)| stream)
    };
    #[cfg(target_os = "macos")]
    let system_capture = || mac_system::start(system_input.clone(), start);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let system_capture = || Err::<(), _>("System audio capture is unsupported on this platform");
    let (system_stream, system_start_failed) = if meeting {
        match system_capture() {
            Ok(stream) => (Some(stream), false),
            Err(error) => {
                log::warn!("Recording microphone only: {error}");
                (None, true)
            }
        }
    } else {
        (None, false)
    };
    ready
        .send(Ok((system_stream.is_some(), clock.clone())))
        .map_err(|e| e.to_string())?;
    if meeting {
        sync_until_stopped([&microphone, &system], stop)?;
    } else {
        let _ = stop.recv();
    }
    let duration = {
        let mut clock = clock.lock().map_err(|e| e.to_string())?;
        let now = Instant::now();
        clock.set_paused(true, now);
        clock.elapsed(now)
    };
    drop(mic_stream);
    #[cfg(target_os = "macos")]
    let system_stop_failed = system_stream.is_some_and(|stream| {
        if let Err(error) = stream.stop_capture() {
            log::warn!("Could not stop system audio capture cleanly: {error}");
            return true;
        }
        false
    });
    #[cfg(not(target_os = "macos"))]
    drop(system_stream);
    #[cfg(not(target_os = "macos"))]
    let system_stop_failed = false;
    let _ = mic_input.sender.send(None);
    let _ = system_input.sender.send(None);
    let mic_incomplete = mic_writer.join().map_err(|_| "Microphone writer failed")?;
    let system_incomplete = system_writer
        .join()
        .map_err(|_| "System audio writer failed")?;
    let elapsed_frames = (duration.as_secs_f64() * 48000.0).ceil() as u64;
    let mut mic = microphone.lock().map_err(|e| e.to_string())?;
    let mut sys = system.lock().map_err(|e| e.to_string())?;
    let frames = elapsed_frames
        .max(mic.file.metadata().map_err(|e| e.to_string())?.len() / 2)
        .max(sys.file.metadata().map_err(|e| e.to_string())?.len() / 2);
    let capture_error = mic.error.as_ref().or(sys.error.as_ref());
    let partial = capture_error.is_some()
        || mic_incomplete
        || system_incomplete
        || system_start_failed
        || system_stop_failed;
    if let Some(error) = capture_error {
        if mic.file.metadata().map_or(true, |file| file.len() == 0)
            && sys.file.metadata().map_or(true, |file| file.len() == 0)
        {
            return Err(error.clone());
        }
        log::warn!("Keeping partial audio recording: {error}");
    }
    if meeting {
        // After a crash the raw tracks, rather than a UI timer, define the
        // recovery timeline. Preserve trailing silence too before splitting.
        if frames > long_call::SINGLE_LIMIT
            && mic.file.metadata().map_err(|e| e.to_string())?.len() / 2 < frames
        {
            mic.file
                .set_len(frames.checked_mul(2).ok_or("Invalid meeting length")?)
                .map_err(|e| e.to_string())?;
        }
        mic.file.sync_all().map_err(|e| e.to_string())?;
        sys.file.sync_all().map_err(|e| e.to_string())?;
    }
    assemble_wav(
        &mut mic.file,
        &mut sys.file,
        frames,
        partial,
        files.as_ref().map(|(j, _)| j.as_ref()),
    )
}

fn assemble_wav(
    mic: &mut std::fs::File,
    sys: &mut std::fs::File,
    frames: u64,
    partial: bool,
    journal: Option<&Journal>,
) -> Result<Recorded, String> {
    assemble_wav_with_limits(
        mic,
        sys,
        frames,
        partial,
        journal,
        long_call::SINGLE_LIMIT,
        long_call::PART_FRAMES,
    )
}

fn assemble_wav_with_limits(
    mic: &mut std::fs::File,
    sys: &mut std::fs::File,
    frames: u64,
    partial: bool,
    journal: Option<&Journal>,
    single_limit: u64,
    part_frames: u64,
) -> Result<Recorded, String> {
    if let Some(j) = journal.filter(|_| frames > single_limit) {
        return long_call::render(j, mic, sys, frames, partial, part_frames);
    }
    let (file, system_audio_present) = write_wav_range(mic, sys, 0, frames, journal)?;
    Ok(Recorded {
        file: RecordingFile::Single(file),
        duration_ms: frames * 1000 / 48000,
        partial,
        channels: if journal.is_some() { 2 } else { 1 },
        system_audio_present,
    })
}

fn write_wav_range(
    mic: &mut std::fs::File,
    sys: &mut std::fs::File,
    start: u64,
    frames: u64,
    journal: Option<&Journal>,
) -> Result<(tempfile::NamedTempFile, bool), String> {
    let meeting = journal.is_some();
    let channels = if meeting { 2 } else { 1 };
    if frames > u64::from(u32::MAX - 36) / (2 * u64::from(channels)) {
        return Err("Recording exceeds the WAV size limit".into());
    }
    let pos = start.checked_mul(2).ok_or("Invalid PCM offset")?;
    mic.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    sys.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
    let file = match journal {
        Some(j) => j.staging()?,
        None => tempfile::Builder::new()
            .prefix("openspeek-")
            .suffix(".wav")
            .tempfile()
            .map_err(|e| e.to_string())?,
    };
    let mut writer = hound::WavWriter::new(
        std::io::BufWriter::new(file.as_file()),
        hound::WavSpec {
            channels,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|e| e.to_string())?;
    let mut mb = [0u8; 8192];
    let mut sb = [0u8; 8192];
    let mut remaining = frames as usize;
    let mut system_signal = SystemSignal::default();
    while remaining > 0 {
        let count = remaining.min(mb.len() / 2);
        mb.fill(0);
        sb.fill(0);
        read_track(mic, &mut mb[..count * 2])?;
        if meeting {
            read_track(sys, &mut sb[..count * 2])?;
        }
        let mut samples = writer.get_i16_writer((count * usize::from(channels)) as u32);
        for i in 0..count {
            samples.write_sample(i16::from_le_bytes([mb[i * 2], mb[i * 2 + 1]]));
            if meeting {
                let sample = i16::from_le_bytes([sb[i * 2], sb[i * 2 + 1]]);
                system_signal.push(sample);
                samples.write_sample(sample);
            }
        }
        samples.flush().map_err(|e| e.to_string())?;
        remaining -= count;
    }
    writer.finalize().map_err(|e| e.to_string())?;
    Ok((file, system_signal.has_signal()))
}

/// Same 100 ms RMS rule used by call review, calculated while assembling WAV
/// so a durable stop does not depend on the webview reading the file afterwards.
#[derive(Default)]
struct SystemSignal {
    square_sum: u64,
    frames: u32,
    windows: u32,
    active: u32,
}

impl SystemSignal {
    fn push(&mut self, sample: i16) {
        if self.active >= 2 {
            return;
        }
        let sample = i64::from(sample);
        self.square_sum += (sample * sample) as u64;
        self.frames += 1;
        if self.frames == 4_800 {
            self.finish_window();
        }
    }
    fn finish_window(&mut self) {
        if self.frames == 0 {
            return;
        }
        // Equivalent to sqrt(mean(sample^2)) / 32768 >= 0.003.
        if self.square_sum as f64 >= f64::from(self.frames) * (32768.0_f64 * 0.003).powi(2) {
            self.active += 1;
        }
        self.windows += 1;
        self.square_sum = 0;
        self.frames = 0;
    }
    fn has_signal(mut self) -> bool {
        self.finish_window();
        self.windows > 0 && self.active >= self.windows.min(2)
    }
}

fn read_track(file: &mut std::fs::File, buffer: &mut [u8]) -> Result<(), String> {
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Ok(())
}
#[cfg(target_os = "macos")]
mod mac_system {
    use super::*;
    use screencapturekit::prelude::*;
    pub(super) fn start(track: TrackInput, start: Instant) -> Result<SCStream, String> {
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
                    let first_sample = ((start.elapsed().as_secs_f64() * 48000.0) as usize)
                        .saturating_sub(mono.len());
                    track.push(AudioPacket {
                        first_sample,
                        dropped_frames: 0,
                        rate: 48000,
                        samples: mono,
                        timestamp: sample.presentation_timestamp().as_seconds(),
                        resumed_at: None,
                    });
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
pub(crate) fn seed_test_dictation(
    state: &AudioState,
    id: uuid::Uuid,
    file: tempfile::NamedTempFile,
) {
    state.0.inner.lock().unwrap().last_dictation = Some((id, Arc::new(file)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meeting_pause_excludes_audio_from_both_channels_and_freezes_the_clock() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let clock = Arc::new(Mutex::new(CaptureClock::new(start)));
        let tracks = [new_track().unwrap(), new_track().unwrap()];
        let capture = tracks.each_ref().map(Clone::clone);
        let [(mic, mic_writer), (sys, sys_writer)] = [
            track_writer(capture[0].clone(), Some((clock.clone(), 0))),
            track_writer(capture[1].clone(), Some((clock.clone(), 1))),
        ];
        let samples = |samples, timestamp| AudioPacket {
            first_sample: 0,
            dropped_frames: 0,
            rate: 48_000,
            samples,
            timestamp,
            resumed_at: None,
        };
        for (input, timestamp) in [(&mic, None), (&sys, Some(99.0))] {
            assert!(input.push_at(samples(vec![0.5; 48], timestamp), at(1)));
        }
        clock.lock().unwrap().set_paused(true, at(1));
        let paused = clock.lock().unwrap().status(at(2500));
        assert!(paused.paused);
        assert_eq!(paused.elapsed_ms, 1);
        assert_eq!(paused.level, 0.0);
        for input in [&mic, &sys] {
            assert!(input.push_at(samples(vec![1.0; 48], None), at(2500)));
        }
        clock.lock().unwrap().set_paused(false, at(3001));
        let mut crossing = vec![1.0; 48];
        crossing.extend(vec![-0.5; 48]);
        for (input, timestamp) in [(&mic, None), (&sys, Some(102.0))] {
            assert!(input.push_at(samples(crossing.clone(), timestamp), at(3002)));
            input.sender.send(None).unwrap();
        }
        assert_eq!(clock.lock().unwrap().status(at(3002)).elapsed_ms, 2);
        assert!(!mic_writer.join().unwrap());
        assert!(!sys_writer.join().unwrap());
        for track in tracks {
            let mut track = track.lock().unwrap();
            let mut bytes = Vec::new();
            track.file.rewind().unwrap();
            track.file.read_to_end(&mut bytes).unwrap();
            let pcm: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes(*b))
                .collect();
            assert_eq!(pcm.len(), 96);
            assert!(pcm[..48].iter().all(|&sample| sample == 16383));
            assert!(pcm[48..].iter().all(|&sample| sample == -16383));
        }
    }

    #[test]
    fn disabled_dictation_cannot_start_recording() {
        let state = AudioState::default();
        assert!(!dictation_enabled(&state));
        assert_eq!(
            start_recording_blocking(
                &state,
                "dictation".into(),
                None,
                CallPreferences::new(None, None)
            )
            .err()
            .as_deref(),
            Some("Диктовка выключена.")
        );
        assert!(configure_dictation(&state, true, || Err("Shortcut unavailable".into())).is_err());
        assert!(!dictation_enabled(&state));
        configure_dictation(&state, true, || Ok(())).unwrap();
        assert!(dictation_enabled(&state));
        let guard = state.0.inner.lock().unwrap();
        assert!(configure_dictation(&state, false, || Ok(())).is_err());
        assert!(dictation_enabled(&state));
        drop(guard);
        configure_dictation(&state, false, || Ok(())).unwrap();
        assert!(!dictation_enabled(&state));
    }

    #[test]
    fn lifecycle_guard_treats_busy_audio_state_as_recording() {
        let state = AudioState::default();
        assert!(!is_recording(&state));
        let guard = state.0.inner.lock().unwrap();
        assert!(is_recording(&state));
        drop(guard);
        assert!(!is_recording(&state));
    }

    #[test]
    fn finalization_releases_audio_lock_and_blocks_new_recordings() {
        let state = AudioState::default();
        let (stop, stopped) = mpsc::channel();
        let (finishing, pending) = mpsc::channel();
        let (finish, release) = mpsc::channel();
        state.0.inner.lock().unwrap().active = Some(Session {
            meeting: true,
            journal: None,
            call_preferences: CallPreferences::new(None, None),
            stop,
            clock: Arc::new(Mutex::new(CaptureClock::new(Instant::now()))),
            thread: thread::spawn(move || {
                stopped.recv().unwrap();
                finishing.send(()).unwrap();
                release.recv().unwrap();
                Err("WAV write failed".into())
            }),
        });
        let result = thread::scope(|scope| {
            let stop = scope.spawn(|| stop_recording_blocking(&state));
            pending.recv().unwrap();
            let finalizing = state.0.inner.try_lock().map(|inner| inner.finalizing);
            let start_blocked = finalizing.as_ref().is_ok_and(|value| *value)
                && start_recording_blocking(
                    &state,
                    "meeting".into(),
                    None,
                    CallPreferences::new(None, None),
                )
                .is_err();
            let update_blocked = begin_update(&state).is_err();
            finish.send(()).unwrap();
            assert!(start_blocked && update_blocked);
            stop.join().unwrap()
        });
        assert_eq!(result.err().as_deref(), Some("WAV write failed"));
        assert!(!is_recording(&state));
    }

    #[test]
    fn resampling_keeps_fractional_frames_across_callbacks() {
        let track = new_track().unwrap();
        for _ in 0..441 {
            save_samples(&track, || 0, 44_100, &[0.2; 100], None, 0);
        }
        let track = track.lock().unwrap();
        assert_eq!(track.next_frame, Some(48_000));
        assert_eq!(track.file.metadata().unwrap().len(), 96_000);
    }

    #[test]
    fn only_calls_persist_before_success_and_archive_is_an_independent_copy() {
        let state = AudioState::default();
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(crate::store::Store::new(dir.path().join("test.db")));
        store.init().unwrap();
        let recording = || {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            file.write_all(b"synthetic-only").unwrap();
            Recorded {
                file: RecordingFile::Single(file),
                duration_ms: 17,
                partial: false,
                channels: 2,
                system_audio_present: true,
            }
        };
        state.set_draft_store(store.clone()).unwrap();
        let dictation = finish_capture(&state, None, recording()).unwrap();
        assert!(finished_recording(&state, &dictation.recording_id)
            .unwrap()
            .is_some());
        assert!(store.list_recording_drafts().unwrap().is_empty());
        let prefs = CallPreferences::new(None, None);
        let journal = Journal::begin(&store, prefs).unwrap();
        let call = finish_capture(&state, Some((&journal, prefs)), recording()).unwrap();
        assert!(finished_recording(&state, &call.recording_id)
            .unwrap()
            .is_none());
        let dest = tempfile::tempdir().unwrap();
        let copy = archive_recording(&state, &call.recording_id, dest.path()).unwrap();
        assert_eq!(
            store.delete_recording_draft(&call.recording_id).unwrap(),
            Some(true)
        );
        assert_eq!(std::fs::read(copy).unwrap(), b"synthetic-only");
    }

    #[test]
    fn stopped_call_preserves_local_context_before_first_job_across_restart() {
        let state = AudioState::default();
        let data = tempfile::tempdir().unwrap();
        let db_path = data.path().join("test.db");
        let store = Arc::new(crate::store::Store::new(&db_path));
        store.init().unwrap();
        state.set_draft_store(store.clone()).unwrap();
        let journal = Journal::begin(&store, CallPreferences::new(Some(5), None)).unwrap();

        // Simulate native capture, including join and the same stop command used
        // by the UI. No upload job or audio-read from the webview is involved.
        let (stop, stopped) = mpsc::channel();
        state.0.inner.lock().unwrap().active = Some(Session {
            meeting: true,
            journal: Some(Arc::new(journal)),
            call_preferences: CallPreferences::new(Some(5), None),
            stop,
            clock: Arc::new(Mutex::new(CaptureClock::new(Instant::now()))),
            thread: thread::spawn(move || {
                stopped.recv().unwrap();
                let file = tempfile::NamedTempFile::new().unwrap();
                let mut writer = hound::WavWriter::new(
                    file.as_file(),
                    hound::WavSpec {
                        channels: 2,
                        sample_rate: 48_000,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )
                .unwrap();
                writer.write_sample(10_i16).unwrap();
                writer.write_sample(0_i16).unwrap();
                writer.finalize().unwrap();
                Ok(Recorded {
                    file: RecordingFile::Single(file),
                    duration_ms: 1,
                    partial: true,
                    channels: 2,
                    system_audio_present: false,
                })
            }),
        });

        let result = stop_recording_blocking(&state).unwrap();
        assert_eq!(result.capture_channels, 2);
        assert!(!result.system_audio_present);
        assert!(result.partial);
        drop(state);
        let reopened = crate::store::Store::new(db_path);
        reopened.init().unwrap();
        reopened.recover_recording_drafts().unwrap();
        let drafts = reopened.list_recording_drafts().unwrap();
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0]["state"], "saved");
        assert_eq!(drafts[0]["attempt_no"], 0);
        assert_eq!(drafts[0]["capture_partial"], true);
        assert_eq!(drafts[0]["capture_channels"], 2);
        assert_eq!(drafts[0]["system_audio_present"], false);
        assert_eq!(
            drafts[0]["intent"],
            serde_json::json!({"speaker_layout":"rm_left_employee_right", "participant_count":5})
        );
        assert_eq!(
            reopened.draft_local_context(&result.recording_id).unwrap(),
            Some((SEPARATE_LAYOUT.into(), 5))
        );
        let file = reopened
            .draft_audio_path(&result.recording_id)
            .unwrap()
            .unwrap();
        assert_eq!(hound::WavReader::open(file).unwrap().spec().channels, 2);
    }

    #[test]
    fn system_signal_matches_review_threshold_and_ignores_padding_or_single_spikes() {
        let mut silence = SystemSignal::default();
        for n in 0..9600 {
            silence.push(if n == 4 { 1000 } else { 0 });
        }
        assert!(!silence.has_signal());
        let mut one_window = SystemSignal::default();
        for n in 0..9600 {
            one_window.push(if n < 4800 { 200 } else { 0 });
        }
        assert!(!one_window.has_signal());
        let mut two_windows = SystemSignal::default();
        for _ in 0..9600 {
            two_windows.push(-200);
        }
        assert!(two_windows.has_signal());
        assert_eq!(
            CallPreferences::new(Some(0), Some("invalid"))
                .capture_context(2, false)
                .speaker_layout,
            MIXED_LAYOUT
        );
        assert_eq!(
            CallPreferences::new(Some(101), None)
                .capture_context(2, true)
                .participant_count,
            2
        );
        assert_eq!(
            CallPreferences::new(Some(2), Some("mixed"))
                .capture_context(2, true)
                .speaker_layout,
            MIXED_LAYOUT
        );
        assert_eq!(
            CallPreferences::new(Some(5), Some(SEPARATE_LAYOUT))
                .capture_context(1, false)
                .speaker_layout,
            MIXED_LAYOUT
        );
    }

    #[test]
    fn finished_recording_lookup_matches_id_and_keeps_file_alive_for_a_reader() {
        let state = AudioState::default();
        let id = uuid::Uuid::new_v4();
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path().to_owned();
        state.0.inner.lock().unwrap().last_dictation = Some((id, Arc::new(file)));
        assert!(finished_recording(&state, "invalid").unwrap().is_none());
        let reader = finished_recording(&state, &id.to_string())
            .unwrap()
            .unwrap();
        state.0.inner.lock().unwrap().last_dictation = None;
        assert!(path.exists());
        drop(reader);
        assert!(!path.exists());
    }

    #[test]
    fn separate_tracks_and_wav_channels() {
        let mic = new_track().unwrap();
        let system = new_track().unwrap();
        save_samples(&mic, || 0, 48000, &[0.5, -0.5], None, 0);
        save_samples(&system, || 0, 48000, &[-0.25, 0.25], None, 0);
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
        save_samples(&track, || 2, 48000, &[0.5, -0.5], None, 0);
        save_samples(&track, || 20, 48000, &[0.25, -0.25], None, 0);
        save_samples(&track, || 1, 48000, &[1.0, -1.0], None, 0);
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
    fn dropped_microphone_packet_leaves_silence_at_the_source_rate() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let input = TrackInput {
            sender,
            incomplete: Arc::new(AtomicBool::new(false)),
            timing: None,
        };
        let track = new_track().unwrap();
        let start = Instant::now();
        let mut dropped = 0;
        let mut capture = |samples: &[f32]| {
            collect(
                &mut dropped,
                &input,
                start,
                24_000,
                1,
                samples.iter().copied(),
            );
        };
        let write_next = || {
            let packet = receiver.recv().unwrap().unwrap();
            save_samples(
                &track,
                || 0,
                packet.rate,
                &packet.samples,
                packet.timestamp,
                packet.dropped_frames,
            );
        };
        capture(&[1.0]);
        capture(&[0.5; 2]);
        write_next();
        capture(&[-1.0]);
        write_next();
        assert!(input.incomplete.load(Ordering::Relaxed));
        let mut track = track.lock().unwrap();
        track.file.rewind().unwrap();
        let mut bytes = Vec::new();
        track.file.read_to_end(&mut bytes).unwrap();
        let samples: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect();
        assert_eq!(samples, [32767, 32767, 0, 0, 0, 0, -32767, -32767]);
    }

    #[test]
    fn media_timestamps_keep_real_gaps_in_system_audio() {
        let track = new_track().unwrap();
        save_samples(&track, || 3, 48000, &[0.5; 48], Some(120.0), 0);
        save_samples(&track, || 900, 48000, &[0.25; 48], Some(120.01), 0);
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

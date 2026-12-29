//! Offline GigaAM v4 CTC recognition with the same pinned assets as the backend.
use ort::{session::Session, value::Tensor};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

const RATE: usize = 16_000;
const BLOCK: usize = 300 * RATE;
const BASE: &str = "https://huggingface.co/ai-babai/gigaam-v4-onnx/resolve/b383b237364db47ff2e0682cde51be5396c97b7b/ctc-e2e";
const SILERO: &str = "https://raw.githubusercontent.com/snakers4/silero-vad/5cd7945676eb32225748052e2e6a0580e4686a08/src/silero_vad/data/silero_vad.onnx";
const ASSETS: [(&str, &str, u64); 4] = [
    (
        "model.int8.onnx",
        "0f61ec8ca69517cb68e24531c5000053b80ab84cf7071cc294571edfae493462",
        242_080_937,
    ),
    (
        "preprocessor.onnx",
        "16766f24ee0b35f680854a1798e65dfc011fe818094b3e29c9fc3a86871d3a7b",
        456_066,
    ),
    (
        "tokens.txt",
        "c6a37fab667d53c37e66835c90083808daa116c3993c5e93ce518b5a3896de6e",
        843,
    ),
    (
        "silero_vad.onnx",
        "1a153a22f4509e292a94e67d6f9b85e8deb25b4988682b7e174c65279d8788e3",
        2_327_524,
    ),
];
const DOWNLOAD_ERROR: &str =
    "Не удалось скачать или сохранить GigaAM. Проверьте интернет и свободное место на диске.";
const HASH_ERROR: &str = "Не удалось проверить файлы GigaAM. Повторите загрузку.";
pub(crate) const GPU_WORKER_ARG: &str = "--gigaam-gpu-worker";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub channel: Option<usize>,
    /// Human-readable speaker label assigned after diarization. `None` means
    /// the segment keeps the channel-based or plain transcript format.
    pub speaker: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Recognition {
    segments: Vec<Segment>,
    partial: bool,
}

pub struct Transcription {
    pub partial: bool,
    pub segments: Vec<Segment>,
    pub device: &'static str,
}

pub fn gpu_device() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("coreml")
    } else if crate::windows_gpu::available().directml {
        Some("directml")
    } else {
        None
    }
}

pub struct AsrService {
    directory: PathBuf,
    ffmpeg: PathBuf,
    ort_path: Option<PathBuf>,
    status: Mutex<Value>,
    prepare_lock: Mutex<bool>,
    recognizer: Mutex<Option<Recognizer>>,
}
impl AsrService {
    pub fn new(data_dir: PathBuf, ffmpeg: PathBuf, ort_path: Option<PathBuf>) -> Self {
        Self {
            directory: data_dir.join("models/gigaam-v4"),
            ffmpeg,
            ort_path,
            status: Mutex::new(json!({"state":"idle"})),
            prepare_lock: Mutex::new(false),
            recognizer: Mutex::new(None),
        }
    }
    pub fn engine(&self) -> &'static str {
        "gigaam-v4-e2e-ctc-int8"
    }
    pub fn status(&self) -> Value {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
    fn set_status(&self, status: Value) {
        *self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }
    pub fn prepare(&self) -> Result<(), String> {
        let mut prepared = self.prepare_lock.lock().map_err(|e| e.to_string())?;
        if *prepared {
            return Ok(());
        }
        self.set_status(json!({"state":"checking"}));
        let result = self.prepare_inner();
        match &result {
            Ok(()) => {
                *prepared = true;
                self.set_status(json!({"state":"ready"}));
            }
            Err(e) => self.set_status(json!({"state":"error", "message":e})),
        }
        result
    }
    fn prepare_inner(&self) -> Result<(), String> {
        fs::create_dir_all(&self.directory).map_err(|_| DOWNLOAD_ERROR.to_string())?;
        let assets = &ASSETS;
        let total: u64 = assets.iter().map(|x| x.2).sum();
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(45))
            .timeout(Duration::from_secs(1200))
            .build()
            .map_err(|_| DOWNLOAD_ERROR.to_string())?;
        let mut completed = 0;
        for &(name, hash, size) in assets {
            let target = self.directory.join(name);
            if file_hash(&target).ok().as_deref() != Some(hash) {
                self.set_status(json!({"state":"downloading", "downloaded_bytes":completed, "total_bytes":total}));
                let temp = self
                    .directory
                    .join(format!("{}.part", uuid::Uuid::new_v4()));
                let download = (|| -> Result<(), String> {
                    let url = if name == "silero_vad.onnx" {
                        SILERO.to_string()
                    } else {
                        format!("{BASE}/{name}")
                    };
                    let mut response = client
                        .get(url)
                        .send()
                        .and_then(|r| r.error_for_status())
                        .map_err(|_| DOWNLOAD_ERROR.to_string())?;
                    let mut output = File::create(&temp).map_err(|_| DOWNLOAD_ERROR.to_string())?;
                    let mut digest = Sha256::new();
                    let mut downloaded = 0u64;
                    let mut buffer = vec![0u8; 1024 * 1024];
                    loop {
                        let n = response
                            .read(&mut buffer)
                            .map_err(|_| DOWNLOAD_ERROR.to_string())?;
                        if n == 0 {
                            break;
                        }
                        output
                            .write_all(&buffer[..n])
                            .map_err(|_| DOWNLOAD_ERROR.to_string())?;
                        digest.update(&buffer[..n]);
                        downloaded += n as u64;
                        self.set_status(json!({"state":"downloading", "downloaded_bytes":(completed + downloaded).min(total), "total_bytes":total}));
                    }
                    if format!("{:x}", digest.finalize()) != hash {
                        return Err(HASH_ERROR.into());
                    }
                    drop(output);
                    // Windows does not replace existing files on rename.
                    if target.exists() {
                        fs::remove_file(&target).map_err(|_| DOWNLOAD_ERROR.to_string())?;
                    }
                    fs::rename(&temp, &target).map_err(|_| DOWNLOAD_ERROR.to_string())?;
                    Ok(())
                })();
                let _ = fs::remove_file(&temp);
                download?;
            }
            completed += size;
        }
        Ok(())
    }
    #[cfg(all(test, feature = "asr-e2e"))]
    pub fn transcribe(&self, path: &Path, is_stereo: bool) -> Result<Transcription, String> {
        self.transcribe_cancelable(path, is_stereo, Arc::new(AtomicBool::new(false)))
    }
    pub fn transcribe_cancelable(
        &self,
        path: &Path,
        is_stereo: bool,
        cancel: Arc<AtomicBool>,
    ) -> Result<Transcription, String> {
        self.prepare()?;
        if cancel.load(Ordering::Acquire) {
            return Err("Обработка отменена.".into());
        }
        let mut guard = self.recognizer.lock().map_err(|e| e.to_string())?;
        let runtime = self.runtime_path();
        if let Some(device) = gpu_device().filter(|_| guard.is_none()) {
            // Once a worker fails, reuse the CPU sessions for subsequent recordings.
            match self.recognize_on_gpu(path, is_stereo, &runtime, &cancel) {
                Ok(result) => {
                    return Ok(Transcription {
                        segments: result.segments,
                        partial: result.partial,
                        device,
                    })
                }
                Err(error) => log::warn!("GigaAM {device} failed; retrying on CPU: {error}"),
            }
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Обработка отменена.".into());
        }
        if guard.is_none() {
            init_runtime(&runtime)?;
            *guard = Some(Recognizer::new(&self.directory, "cpu", &runtime)?);
        }
        let result = Self::recognize_file(
            &self.ffmpeg,
            path,
            is_stereo,
            guard.as_mut().unwrap(),
            cancel,
        )?;
        Ok(Transcription {
            segments: result.segments,
            partial: result.partial,
            device: "cpu",
        })
    }

    fn runtime_path(&self) -> PathBuf {
        self.ort_path
            .clone()
            .or_else(|| {
                std::env::var_os("ORT_DYLIB_PATH")
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
            })
            .unwrap_or_else(|| {
                PathBuf::from(if cfg!(target_os = "windows") {
                    "onnxruntime.dll"
                } else if cfg!(target_os = "macos") {
                    "libonnxruntime.dylib"
                } else {
                    "libonnxruntime.so"
                })
            })
    }

    fn recognize_on_gpu(
        &self,
        path: &Path,
        is_stereo: bool,
        runtime: &Path,
        cancel: &AtomicBool,
    ) -> Result<Recognition, String> {
        let dir = tempfile::tempdir().map_err(|error| error.to_string())?;
        let output = dir.path().join("segments.json");
        let mut command = Command::new(std::env::current_exe().map_err(|error| error.to_string())?);
        command
            .arg(GPU_WORKER_ARG)
            .arg(&self.directory)
            .arg(&self.ffmpeg)
            .arg(runtime)
            .arg(path)
            .arg(&output)
            .arg(if is_stereo { "stereo" } else { "mono" });
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        run_gpu_command(&mut command, &output, Duration::from_secs(1800), cancel)
    }

    fn recognize_file(
        ffmpeg: &Path,
        path: &Path,
        is_stereo: bool,
        recognizer: &mut Recognizer,
        cancel: Arc<AtomicBool>,
    ) -> Result<Recognition, String> {
        let options = Arc::new(ort::session::RunOptions::new().map_err(|e| e.to_string())?);
        let done = Arc::new(AtomicBool::new(false));
        // ORT supports terminating an active Run from another thread.
        let (options_for_worker, done_for_worker, cancel_for_worker) =
            (options.clone(), done.clone(), cancel.clone());
        let watcher = std::thread::spawn(move || {
            while !done_for_worker.load(Ordering::Acquire) {
                if cancel_for_worker.load(Ordering::Acquire) {
                    let _ = options_for_worker.terminate();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let result =
            Self::recognize_file_inner(ffmpeg, path, is_stereo, recognizer, &cancel, &options);
        done.store(true, Ordering::Release);
        let _ = watcher.join();
        result
    }
    fn recognize_file_inner(
        ffmpeg: &Path,
        path: &Path,
        is_stereo: bool,
        recognizer: &mut Recognizer,
        cancel: &Arc<AtomicBool>,
        options: &ort::session::RunOptions,
    ) -> Result<Recognition, String> {
        let mut segments = Vec::new();
        let mut channel_error = None;
        for channel in if is_stereo {
            vec![Some(0), Some(1)]
        } else {
            vec![None]
        } {
            if cancel.load(Ordering::Acquire) {
                return Err("Обработка отменена.".into());
            }
            let result = (|| -> Result<(), String> {
                let mut command = Command::new(ffmpeg);
                command
                    .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
                    .arg(path)
                    .args(["-map", "0:a:0", "-vn"]);
                if let Some(c) = channel {
                    command.args(["-af", &format!("pan=mono|c0=c{c}")]);
                } else {
                    command.args(["-ac", "1"]);
                }
                command
                    .args(["-ar", "16000", "-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"])
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    command.creation_flags(0x08000000);
                }
                let mut child = command
                    .spawn()
                    .map_err(|_| "Не найден FFmpeg для локальной расшифровки.".to_string())?;
                let mut stdout = child
                    .stdout
                    .take()
                    .ok_or("Не удалось прочитать аудио для локальной расшифровки.")?;
                let cancel_inference = cancel.clone();
                let (abort_ffmpeg, cancelled) = std::sync::mpsc::channel();
                let watchdog = std::thread::spawn(move || {
                    let deadline = std::time::Instant::now() + Duration::from_secs(1800);
                    loop {
                        if cancel_inference.load(Ordering::Acquire) {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err("Обработка отменена.".into());
                        }
                        match child.try_wait() {
                            Ok(Some(status)) => return Ok(status),
                            Err(error) => {
                                let _ = child.kill();
                                let _ = child.wait();
                                return Err(error.to_string());
                            }
                            Ok(None) => {}
                        }
                        let remaining =
                            deadline.saturating_duration_since(std::time::Instant::now());
                        if remaining.is_zero() {
                            let _ = child.kill();
                            let _ = child.wait();
                            return Err("Истекло время локальной расшифровки аудио.".into());
                        }
                        if !matches!(
                            cancelled.recv_timeout(remaining.min(Duration::from_millis(100))),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        ) {
                            let _ = child.kill();
                            return child.wait().map_err(|error| error.to_string());
                        }
                    }
                });
                let result = (|| -> Result<(), String> {
                    let mut offset = 0usize;
                    let mut bytes = vec![0u8; BLOCK * 2];
                    loop {
                        let mut used = 0;
                        while used < bytes.len() {
                            let n = stdout.read(&mut bytes[used..]).map_err(|e| e.to_string())?;
                            if n == 0 {
                                break;
                            }
                            used += n;
                        }
                        if used == 0 {
                            break;
                        }
                        let samples: Vec<f32> = bytes[..used]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|p| i16::from_le_bytes(*p) as f32 / 32768.0)
                            .collect();
                        if samples.len() >= 512 && samples.iter().any(|&v| v != 0.0) {
                            for (start, end, text) in recognizer.recognize(&samples, options)? {
                                if !text.is_empty() {
                                    segments.push(Segment {
                                        start: (offset + start) as f64 / RATE as f64,
                                        end: (offset + end) as f64 / RATE as f64,
                                        text,
                                        channel,
                                        speaker: None,
                                    });
                                }
                            }
                        }
                        offset += samples.len();
                    }
                    Ok(())
                })();
                drop(stdout);
                if result.is_err() {
                    let _ = abort_ffmpeg.send(());
                }
                let status = watchdog
                    .join()
                    .map_err(|_| "Не удалось дождаться FFmpeg.")??;
                result?;
                if !status.success() {
                    return Err("Не удалось прочитать аудио для локальной расшифровки.".into());
                }
                Ok(())
            })();
            if let Err(error) = result {
                log::warn!("Local transcription channel {channel:?} was incomplete: {error}");
                channel_error = Some(error);
            }
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Обработка отменена.".into());
        }
        if segments.is_empty() {
            if let Some(error) = channel_error {
                return Err(error);
            }
        }
        Ok(Recognition {
            segments,
            partial: channel_error.is_some(),
        })
    }
}

fn init_runtime(runtime: &Path) -> Result<(), String> {
    // ort can panic for a malformed library or unsupported API.
    std::panic::catch_unwind(|| -> Result<(), String> {
        ort::init_from(runtime)
            .map_err(|error| error.to_string())?
            .commit();
        let _ = ort::api();
        Ok(())
    })
    .map_err(|_| "Не удалось загрузить ONNX Runtime.".to_string())?
}

fn run_gpu_command(
    command: &mut Command,
    output: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<Recognition, String> {
    let status = crate::process::run_command_cancelable(
        command,
        timeout,
        "Не удалось завершить GigaAM на ускорителе.",
        cancel,
    )?;
    if !status.success() {
        return Err(format!(
            "Процесс GigaAM на ускорителе завершился с ошибкой: {status}"
        ));
    }
    let file = File::open(output).map_err(|error| error.to_string())?;
    serde_json::from_reader(std::io::BufReader::new(file)).map_err(|error| error.to_string())
}

pub(crate) fn run_gpu_worker(args: impl Iterator<Item = OsString>) -> Result<(), String> {
    let args: Vec<_> = args.collect();
    let [directory, ffmpeg, runtime, input, output, layout] = args.as_slice() else {
        return Err("Некорректные параметры процесса GigaAM.".into());
    };
    let device = gpu_device().ok_or("На этой платформе запуск GigaAM на ускорителе недоступен.")?;
    let stereo = match layout.to_str() {
        Some("stereo") => true,
        Some("mono") => false,
        _ => return Err("Некорректная раскладка каналов GigaAM.".into()),
    };
    let runtime = Path::new(runtime);
    init_runtime(runtime)?;
    let mut recognizer = Recognizer::new(Path::new(directory), device, runtime)?;
    let segments = AsrService::recognize_file(
        Path::new(ffmpeg),
        Path::new(input),
        stereo,
        &mut recognizer,
        Arc::new(AtomicBool::new(false)),
    )?;
    let mut file = File::create(output).map_err(|error| error.to_string())?;
    serde_json::to_writer(&mut file, &segments).map_err(|error| error.to_string())
}

fn file_hash(path: &Path) -> std::io::Result<String> {
    let mut f = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

#[cfg(windows)]
fn load_directml(runtime: &Path) -> Result<(), String> {
    use std::{os::windows::ffi::OsStrExt, sync::OnceLock};
    use windows::{
        core::PCWSTR,
        Win32::System::LibraryLoader::{
            LoadLibraryExW, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        },
    };

    static LOADED: OnceLock<Result<(), String>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            let runtime = runtime.canonicalize().map_err(|error| error.to_string())?;
            for name in ["dxil.dll", "dxcompiler.dll", "DirectML.dll"] {
                let path = runtime.with_file_name(name);
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                // ONNX Runtime can reference these libraries until process exit.
                unsafe {
                    LoadLibraryExW(
                        PCWSTR(wide.as_ptr()),
                        None,
                        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
                    )
                }
                .map_err(|error| format!("{name}: {error}"))?;
            }
            Ok(())
        })
        .clone()
}

#[cfg(not(windows))]
fn load_directml(_: &Path) -> Result<(), String> {
    Err("DirectML доступен только на Windows.".into())
}

struct Recognizer {
    vad: Session,
    frontend: Session,
    model: Session,
    blank: usize,
    tokens: Vec<String>,
}
impl Recognizer {
    fn new(dir: &Path, device: &'static str, runtime: &Path) -> Result<Self, String> {
        let make = |name: &str, threads| -> Result<Session, String> {
            Session::builder()
                .map_err(|e| e.to_string())?
                .with_intra_threads(threads)
                .map_err(|e| e.to_string())?
                .commit_from_file(dir.join(name))
                .map_err(|e| e.to_string())
        };
        let vad = make("silero_vad.onnx", 1)?;
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .min(4);
        let frontend = make("preprocessor.onnx", threads)?;
        let mut builder = Session::builder()
            .and_then(|builder| builder.with_intra_threads(threads))
            .map_err(|e| e.to_string())?;
        if device == "directml" {
            load_directml(runtime)?;
            builder = builder
                .with_memory_pattern(false)
                .and_then(|builder| builder.with_parallel_execution(false))
                .and_then(|builder| {
                    builder.with_execution_providers([ort::ep::DirectML::default()
                        .build()
                        .error_on_failure()])
                })
                .map_err(|e| e.to_string())?;
        } else if device == "coreml" {
            builder = builder
                .with_execution_providers([ort::ep::CoreML::default()
                    .with_compute_units(ort::ep::coreml::ComputeUnits::CPUAndGPU)
                    // The GigaAM graph contains dynamically sized attention subgraphs
                    // that fail to resize in Core ML. Keep those subgraphs on CPU.
                    .with_static_input_shapes(true)
                    .build()
                    .error_on_failure()])
                .map_err(|e| e.to_string())?;
        }
        let model = builder
            .commit_from_file(dir.join("model.int8.onnx"))
            .map_err(|e| e.to_string())?;
        let mut tokens = Vec::new();
        for line in fs::read_to_string(dir.join("tokens.txt"))
            .map_err(|e| e.to_string())?
            .lines()
        {
            let (token, index) = line.rsplit_once(' ').ok_or("Invalid GigaAM token")?;
            let index: usize = index
                .parse()
                .map_err(|e: std::num::ParseIntError| e.to_string())?;
            if tokens.len() <= index {
                tokens.resize(index + 1, String::new());
            }
            tokens[index] = token.replace('▁', " ");
        }
        let blank = model
            .metadata()
            .map_err(|e| e.to_string())?
            .custom("blank_id")
            .ok_or("Missing GigaAM blank_id")?
            .parse()
            .map_err(|e: std::num::ParseIntError| e.to_string())?;
        Ok(Self {
            vad,
            frontend,
            model,
            blank,
            tokens,
        })
    }
    fn recognize(
        &mut self,
        waveform: &[f32],
        options: &ort::session::RunOptions,
    ) -> Result<Vec<(usize, usize, String)>, String> {
        let mut result = Vec::new();
        for (start, end) in self.regions(waveform, options)? {
            let clip = &waveform[start..end];
            if clip.len() < 320 {
                continue;
            }
            let outputs = self.frontend.run_with_options(ort::inputs!["waveforms" => Tensor::from_array(([1,clip.len()], clip.to_vec())).map_err(|e| e.to_string())?, "waveform_lengths" => Tensor::from_array(([1], vec![clip.len() as i64])).map_err(|e| e.to_string())?],options).map_err(|e| e.to_string())?;
            let (shape, features) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            let features = Tensor::from_array((
                shape.iter().map(|&x| x as usize).collect::<Vec<_>>(),
                features.to_vec(),
            ))
            .map_err(|e| e.to_string())?;
            let (shape, lengths) = outputs[1]
                .try_extract_tensor::<i64>()
                .map_err(|e| e.to_string())?;
            let lengths = Tensor::from_array((
                shape.iter().map(|&x| x as usize).collect::<Vec<_>>(),
                lengths.to_vec(),
            ))
            .map_err(|e| e.to_string())?;
            let outputs = self
                .model
                .run_with_options(
                    ort::inputs!["features" => features, "feature_lengths" => lengths],
                    options,
                )
                .map_err(|e| e.to_string())?;
            let (shape, logits) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            let encoded = *outputs[1]
                .try_extract_tensor::<i64>()
                .map_err(|e| e.to_string())?
                .1
                .first()
                .ok_or("Invalid GigaAM lengths")?;
            if shape.len() != 3 {
                return Err("Invalid GigaAM output".into());
            }
            let vocab = shape[2] as usize;
            let frames = (encoded as usize).min(shape[1] as usize);
            let mut previous = None;
            let mut text = String::new();
            for frame in logits.chunks_exact(vocab).take(frames) {
                let label = frame
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.total_cmp(b.1))
                    .map(|(i, _)| i)
                    .unwrap_or(self.blank);
                if previous != Some(label) && label != self.blank {
                    text.push_str(self.tokens.get(label).ok_or("Unknown GigaAM token")?);
                }
                previous = Some(label);
            }
            result.push((start, end, text.trim().to_string()));
        }
        Ok(result)
    }
    fn regions(
        &mut self,
        audio: &[f32],
        options: &ort::session::RunOptions,
    ) -> Result<Vec<(usize, usize)>, String> {
        let mut state = vec![0f32; 256];
        let mut raw = Vec::new();
        let mut active = false;
        let mut start = 0;
        for (i, chunk) in audio.chunks(512).enumerate() {
            let pos = i * 512;
            let mut frame = vec![0f32; 576];
            let context_start = pos.saturating_sub(64);
            let context = &audio[context_start..pos];
            frame[64 - context.len()..64].copy_from_slice(context);
            frame[64..64 + chunk.len()].copy_from_slice(chunk);
            let outputs = self.vad.run_with_options(ort::inputs!["input" => Tensor::from_array(([1,576], frame)).map_err(|e| e.to_string())?, "state" => Tensor::from_array(([2,1,128], state)).map_err(|e| e.to_string())?, "sr" => Tensor::from_array(([1], vec![RATE as i64])).map_err(|e| e.to_string())?],options).map_err(|e| e.to_string())?;
            let (_, probability) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?;
            let p = probability[0];
            state = outputs[1]
                .try_extract_tensor::<f32>()
                .map_err(|e| e.to_string())?
                .1
                .to_vec();
            if !active && p >= 0.5 {
                active = true;
                start = pos;
            } else if active && p < 0.35 {
                active = false;
                raw.push((start, pos));
            }
        }
        if active {
            raw.push((start, audio.len().div_ceil(512) * 512));
        }
        Ok(merge_regions(&raw, audio.len()))
    }
}
fn merge_regions(raw: &[(usize, usize)], len: usize) -> Vec<(usize, usize)> {
    let (pad, min_speech, max_speech, min_silence) = (480isize, 3040isize, 319040isize, 2560isize);
    let (mut current_start, mut current_end) = (-1_000_000_000isize, -1_000_000_000isize);
    let mut out = Vec::new();
    for (mut start, end) in raw
        .iter()
        .map(|&(s, e)| (s as isize, e as isize))
        .chain([(len as isize, len as isize), (1_000_000_000, 1_000_000_000)])
    {
        if start - current_end < min_silence && end - current_start < max_speech {
            current_end = end;
        } else {
            if current_start < len as isize
                && current_end > current_start
                && current_end - current_start > min_speech
            {
                out.push((
                    (current_start - pad).max(0) as usize,
                    (current_end + pad).min(len as isize) as usize,
                ));
            }
            while end - start > max_speech {
                out.push((
                    (start - pad).max(0) as usize,
                    (start + max_speech + pad).min(len as isize) as usize,
                ));
                start += max_speech;
            }
            current_start = start;
            current_end = end;
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn gpu_worker_output_requires_a_successful_process_and_valid_segments() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("segments.json");
        let run = |script, timeout| {
            run_gpu_command(
                Command::new("/bin/sh")
                    .args(["-c", script])
                    .arg("worker")
                    .arg(&output),
                &output,
                timeout,
                &AtomicBool::new(false),
            )
        };
        let seconds = Duration::from_secs(2);
        let result = run(
            r#"printf '%s' '{"partial":true,"segments":[{"start":0.0,"end":1.0,"text":"Проверка","channel":0,"speaker":null}]}' > "$1""#,
            seconds,
        )
        .unwrap();
        assert!(result.partial);
        assert_eq!(result.segments[0].text, "Проверка");
        assert_eq!(result.segments[0].channel, Some(0));
        assert!(run("kill -KILL $$", seconds).is_err());
        assert!(run(r#"printf incomplete > "$1""#, seconds).is_err());
        let started = Instant::now();
        assert!(run("exec /bin/sleep 20", Duration::from_millis(250)).is_err());
        assert!(started.elapsed() < Duration::from_secs(8));
    }

    #[cfg(all(target_os = "macos", feature = "asr-e2e"))]
    #[test]
    #[ignore = "requires staged ONNX Runtime and a local GigaAM model cache"]
    fn coreml_handles_speech_at_different_lengths() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let resources = root.join("runtime");
        let runtime = crate::ort_path(&resources).expect("ONNX Runtime must be staged");
        let directory = std::env::var_os("OPENSPEEK_TEST_MODEL_CACHE")
            .expect("Set OPENSPEEK_TEST_MODEL_CACHE to the GigaAM model directory");
        init_runtime(&runtime).unwrap();
        let mut recognizer = Recognizer::new(Path::new(&directory), "coreml", &runtime).unwrap();
        for name in ["01-mono.ogg", "02-mono.ogg", "03-mono.ogg", "04-video.mp4"] {
            let result = AsrService::recognize_file(
                &resources.join("bin/ffmpeg"),
                &root.join("tests/fixtures/gigaam").join(name),
                false,
                &mut recognizer,
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert!(
                result
                    .segments
                    .iter()
                    .any(|segment| !segment.text.is_empty()),
                "{name}"
            );
        }
    }
}

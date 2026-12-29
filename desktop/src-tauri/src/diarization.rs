//! Local speaker diarization through the pinned NVIDIA NeMo-Speech.cpp CLI.
//!
//! The model is downloaded on first use and cached by content hash. The CLI
//! receives a mono 16 kHz PCM16 WAV and returns RTTM, which we convert into
//! intervals for the existing ASR segment pipeline.
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

const MODEL_REVISION: &str = "52a432672732425e4c19765b9fec9b5810e6f4ba";
const MODEL_FILE: &str = "Nemotron-3-Diarization.q8_0.gguf";
const MODEL_HASH: &str = "08456d9e22cd9a323c0364d98375f3746d6e68507ebb705cd46438c534c7a3a1";
const MODEL_SIZE: u64 = 107_012_128;
const MODEL_URL: &str = "https://huggingface.co/nvidia/Nemotron-3-Diarization/resolve";
const DOWNLOAD_ERROR: &str =
    "Не удалось скачать или сохранить модель диаризации. Проверьте интернет и свободное место на диске.";
const HASH_ERROR: &str = "Не удалось проверить файл модели диаризации. Повторите загрузку.";
const BINARY_ERROR: &str = "Не найден компонент диаризации NeMo-Speech. Переустановите svodka.";
const PROCESS_ERROR: &str = "NeMo-Speech завершился с ошибкой.";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SpeakerTurn {
    pub start: f64,
    pub end: f64,
    /// Zero-based speaker index in first-arrival order.
    pub speaker: usize,
}

pub struct Diarization {
    pub turns: Vec<SpeakerTurn>,
    pub device: &'static str,
}

pub fn gpu_device() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("metal")
    } else if crate::windows_gpu::available().vulkan {
        Some("vulkan")
    } else {
        None
    }
}

pub struct DiarizationService {
    directory: PathBuf,
    binary: PathBuf,
    status: Mutex<Value>,
    prepare_lock: Mutex<bool>,
    run_lock: Mutex<()>,
}

impl DiarizationService {
    pub fn new(data_dir: PathBuf, binary: PathBuf) -> Self {
        Self {
            directory: data_dir.join("models/nemotron-3-diarization"),
            binary,
            status: Mutex::new(json!({"state":"idle"})),
            prepare_lock: Mutex::new(false),
            run_lock: Mutex::new(()),
        }
    }

    pub fn model_name(&self) -> &'static str {
        "nemotron-3-diarization-q8_0"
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

    /// Download and verify the GGUF weights once. Safe to call from several
    /// requests: the first caller downloads while the others wait.
    pub fn prepare(&self) -> Result<(), String> {
        let mut prepared = self.prepare_lock.lock().map_err(|e| e.to_string())?;
        if *prepared {
            return Ok(());
        }
        self.set_status(json!({
            "state":"checking",
            "model":MODEL_FILE,
            "revision":MODEL_REVISION,
        }));
        if !binary_available(&self.binary) {
            self.set_status(json!({"state":"error", "message":BINARY_ERROR}));
            return Err(BINARY_ERROR.into());
        }
        let result = self.prepare_inner();
        match &result {
            Ok(()) => {
                *prepared = true;
                self.set_status(json!({
                    "state":"ready",
                    "model":MODEL_FILE,
                    "revision":MODEL_REVISION,
                }));
            }
            Err(error) => self.set_status(json!({"state":"error", "message":error})),
        }
        result
    }

    fn prepare_inner(&self) -> Result<(), String> {
        fs::create_dir_all(&self.directory).map_err(|_| DOWNLOAD_ERROR.to_string())?;
        let target = self.directory.join(MODEL_FILE);
        if file_hash(&target).ok().as_deref() == Some(MODEL_HASH) {
            write_revision(&self.directory);
            return Ok(());
        }

        let temp = self
            .directory
            .join(format!("{MODEL_FILE}.{}.part", uuid::Uuid::new_v4()));
        let download = (|| -> Result<(), String> {
            let client = reqwest::blocking::Client::builder()
                .connect_timeout(Duration::from_secs(45))
                .timeout(Duration::from_secs(1800))
                .build()
                .map_err(|_| DOWNLOAD_ERROR.to_string())?;
            let mut response = client
                .get(format!("{MODEL_URL}/{MODEL_REVISION}/{MODEL_FILE}"))
                .send()
                .and_then(|r| r.error_for_status())
                .map_err(|_| DOWNLOAD_ERROR.to_string())?;
            let mut output = File::create(&temp).map_err(|_| DOWNLOAD_ERROR.to_string())?;
            let mut digest = Sha256::new();
            let mut downloaded = 0u64;
            let mut buffer = vec![0u8; 1024 * 1024];
            self.set_status(json!({
                "state":"downloading",
                "downloaded_bytes":0,
                "total_bytes":MODEL_SIZE,
                "model":MODEL_FILE,
                "revision":MODEL_REVISION,
            }));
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
                self.set_status(json!({
                    "state":"downloading",
                    "downloaded_bytes":downloaded.min(MODEL_SIZE),
                    "total_bytes":MODEL_SIZE,
                    "model":MODEL_FILE,
                    "revision":MODEL_REVISION,
                }));
            }
            if downloaded != MODEL_SIZE || format!("{:x}", digest.finalize()) != MODEL_HASH {
                return Err(HASH_ERROR.into());
            }
            drop(output);
            // Windows does not replace an existing file on rename.
            if target.exists() {
                fs::remove_file(&target).map_err(|_| DOWNLOAD_ERROR.to_string())?;
            }
            fs::rename(&temp, &target).map_err(|_| DOWNLOAD_ERROR.to_string())?;
            write_revision(&self.directory);
            Ok(())
        })();
        let _ = fs::remove_file(&temp);
        download
    }

    /// Run the native CLI and return validated RTTM intervals. Only one
    /// diarization process runs at a time; the timeout is derived from the
    /// WAV duration so a hung process cannot block the app forever.
    #[cfg(test)]
    pub fn diarize(&self, wav: &Path) -> Result<Diarization, String> {
        self.diarize_cancelable(wav, &AtomicBool::new(false))
    }
    pub fn diarize_cancelable(
        &self,
        wav: &Path,
        cancel: &AtomicBool,
    ) -> Result<Diarization, String> {
        let _run = self.run_lock.lock().map_err(|e| e.to_string())?;
        self.prepare()?;
        if !wav.is_file() {
            return Err("Не удалось подготовить аудио для диаризации.".into());
        }
        self.run_with_fallback_cancelable(wav, gpu_device(), timeout_for(wav), cancel)
    }

    #[cfg(all(test, unix))]
    fn run_with_fallback(
        &self,
        wav: &Path,
        accelerator: Option<&'static str>,
        timeout: Duration,
    ) -> Result<Diarization, String> {
        self.run_with_fallback_cancelable(wav, accelerator, timeout, &AtomicBool::new(false))
    }
    fn run_with_fallback_cancelable(
        &self,
        wav: &Path,
        accelerator: Option<&'static str>,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Diarization, String> {
        if cancel.load(Ordering::Acquire) {
            return Err("Обработка отменена.".into());
        }
        if let Some(device) = accelerator {
            let gpu = self
                .binary
                .parent()
                .and_then(Path::parent)
                .zip(self.binary.file_name())
                .map(|(root, name)| root.join("gpu/bin").join(name))
                .filter(|path| path.is_file());
            if let Some(binary) = gpu {
                match self.run(
                    &binary,
                    wav,
                    device,
                    timeout.min(Duration::from_secs(120)),
                    cancel,
                ) {
                    Ok(turns) => return Ok(Diarization { turns, device }),
                    Err(error) => log::warn!("NeMo {device} failed; retrying on CPU: {error}"),
                }
            }
        }
        if cancel.load(Ordering::Acquire) {
            return Err("Обработка отменена.".into());
        }
        let turns = self.run(&self.binary, wav, "cpu", timeout, cancel)?;
        Ok(Diarization {
            turns,
            device: "cpu",
        })
    }

    fn run(
        &self,
        binary: &Path,
        wav: &Path,
        device: &str,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<Vec<SpeakerTurn>, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let rttm = dir.path().join("diarization.rttm");
        let mut command = Command::new(binary);
        command
            .arg("diarize")
            .arg(wav)
            .args(["--model"])
            .arg(self.directory.join(MODEL_FILE))
            .args(["--format", "rttm", "--output"])
            .arg(&rttm)
            // `v3-offline` is a stateful streaming preset with larger chunks,
            // not the short-audio `--offline` full-attention path. It keeps
            // speaker identity across long recordings and is much faster on CPU.
            .args([
                "--preset",
                "v3-offline",
                "--device",
                if device == "vulkan" {
                    "vulkan:0"
                } else {
                    device
                },
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn().map_err(|_| BINARY_ERROR.to_string())?;
        let stderr = child.stderr.take().map(|mut stream| {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = stream.read_to_string(&mut text);
                text
            })
        });
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline && !cancel.load(Ordering::Acquire) => {
                    std::thread::sleep(Duration::from_millis(100))
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(handle) = stderr {
                        let _ = handle.join();
                    }
                    if let Err(error) = result {
                        log::warn!("Could not wait for diarization: {error}");
                        return Err(PROCESS_ERROR.into());
                    }
                    return Err("Диаризация не завершилась за отведённое время.".into());
                }
            }
        };
        let stderr = stderr
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        if !status.success() {
            let detail = stderr
                .trim()
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            let detail: String = detail.chars().take(300).collect();
            return Err(if detail.is_empty() {
                PROCESS_ERROR.into()
            } else {
                format!("{PROCESS_ERROR} {detail}")
            });
        }
        let content = fs::read_to_string(&rttm).map_err(|_| PROCESS_ERROR.to_string())?;
        Ok(parse_rttm(&content))
    }
}

fn timeout_for(wav: &Path) -> Duration {
    // 16 kHz mono PCM16 is 32 000 bytes per second. Give the CPU build roughly
    // eight times real time, with a two-minute floor and a one-hour ceiling.
    let seconds = fs::metadata(wav)
        .map(|meta| meta.len() as f64 / 32_000.0)
        .unwrap_or(0.0);
    Duration::from_secs_f64((seconds * 8.0).clamp(120.0, 3600.0))
}

fn binary_available(path: &Path) -> bool {
    if path.is_absolute() || path.components().count() > 1 {
        return path.is_file();
    }
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join(path).is_file()))
        .unwrap_or(false)
}

fn write_revision(directory: &Path) {
    let _ = fs::write(directory.join("revision.txt"), MODEL_REVISION);
}

fn file_hash(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Parse RTTM `SPEAKER` lines, ignore malformed rows, and renumber speakers by
/// first arrival so the UI never shows gaps such as "Участник 3" alone.
pub(crate) fn parse_rttm(content: &str) -> Vec<SpeakerTurn> {
    let mut raw: Vec<(f64, f64, &str)> = Vec::new();
    for line in content.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 8 || fields[0] != "SPEAKER" {
            continue;
        }
        let Ok(start) = fields[3].parse::<f64>() else {
            continue;
        };
        let Ok(duration) = fields[4].parse::<f64>() else {
            continue;
        };
        if !start.is_finite() || !duration.is_finite() || start < 0.0 || duration <= 0.0 {
            continue;
        }
        let end = start + duration;
        if !end.is_finite() || end <= start {
            continue;
        }
        let speaker = fields[7];
        if speaker.is_empty() || speaker == "<NA>" {
            continue;
        }
        raw.push((start, end, speaker));
    }
    raw.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut ids = std::collections::HashMap::new();
    raw.into_iter()
        .map(|(start, end, speaker)| {
            let next = ids.len();
            let speaker = *ids.entry(speaker).or_insert(next);
            SpeakerTurn {
                start,
                end,
                speaker,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rttm_parser_keeps_valid_intervals_and_renumbers_by_arrival() {
        let turns = parse_rttm(
            "SPEAKER mix 1 2.000 1.500 <NA> <NA> speaker_7 <NA> <NA>\n\
             SPEAKER mix 1 4.000 2.000 <NA> <NA> speaker_2 <NA> <NA>\n\
             SPEAKER mix 1 bad 2.000 <NA> <NA> speaker_3 <NA> <NA>\n\
             SPEAKER mix 1 -1.000 2.000 <NA> <NA> speaker_3 <NA> <NA>\n\
             SPEAKER mix 1 8.000 0.000 <NA> <NA> speaker_3 <NA> <NA>\n\
             SPEAKER mix 1 5.000 1.000 <NA> <NA> speaker_7 <NA> <NA>\n",
        );
        assert_eq!(turns.len(), 3);
        assert_eq!(turns[0].speaker, 0);
        assert_eq!(turns[1].speaker, 1);
        assert_eq!(turns[2].speaker, 0);
        assert_eq!(turns[0].start, 2.0);
        assert_eq!(turns[2].end, 6.0);
    }

    #[test]
    fn rttm_parser_preserves_leading_silence() {
        let turns = parse_rttm("SPEAKER mix 1 3.250 1.000 <NA> <NA> speaker_1 <NA> <NA>\n");
        assert_eq!(turns[0].start, 3.25);
        assert_eq!(turns[0].end, 4.25);
    }

    #[cfg(unix)]
    fn fake_nemo(path: &Path, script: &str) {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, format!("#!/bin/sh\n{script}")).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn gpu_diarization_retries_failed_or_hung_workers_on_cpu() {
        let dir = tempfile::tempdir().unwrap();
        let cpu = dir.path().join("nemo/bin/nemo-speech");
        let gpu = dir.path().join("nemo/gpu/bin/nemo-speech");
        let wav = dir.path().join("recording.wav");
        let script = |device, start| {
            format!(
            "while [ \"$#\" -gt 0 ]; do\n case \"$1\" in --output) output=$2;; --device) device=$2;; esac\n shift\n done\n [ \"$device\" = {device} ] || exit 1\n printf '%s\\n' 'SPEAKER mix 1 {start} 1 <NA> <NA> s1 <NA> <NA>' > \"$output\"\n"
        )
        };
        fake_nemo(&cpu, &script("cpu", 1));
        fake_nemo(&gpu, &script("metal", 2));
        let service = DiarizationService::new(dir.path().into(), cpu);
        // A successful worker can take a few seconds to spawn on a busy runner.
        let timeout = Duration::from_secs(10);
        let result = service.run_with_fallback(&wav, None, timeout).unwrap();
        assert_eq!(result.device, "cpu");
        assert_eq!(result.turns[0].start, 1.0);
        let result = service
            .run_with_fallback(&wav, Some("metal"), timeout)
            .unwrap();
        assert_eq!(result.device, "metal");
        assert_eq!(result.turns[0].start, 2.0);

        for failure in ["exit 2", "exec /bin/sleep 20"] {
            fake_nemo(&gpu, failure);
            let started = Instant::now();
            let result = service
                .run_with_fallback(&wav, Some("metal"), Duration::from_secs(3))
                .unwrap();
            assert_eq!(result.device, "cpu");
            assert_eq!(result.turns[0].start, 1.0);
            assert!(started.elapsed() < Duration::from_secs(12));
        }
        fs::remove_file(gpu).unwrap();
        let result = service
            .run_with_fallback(&wav, Some("metal"), timeout)
            .unwrap();
        assert_eq!(result.device, "cpu");
    }

    #[test]
    #[ignore = "requires the bundled NeMo-Speech runtime, a cached GGUF, and a labelled WAV"]
    fn real_cli_returns_turns_for_a_three_speaker_recording() {
        let resources = Path::new(env!("CARGO_MANIFEST_DIR")).join("runtime");
        let binary = crate::nemo_speech_path(&resources);
        let model = std::env::var_os("OPENSPEEK_DIARIZATION_MODEL")
            .expect("Set OPENSPEEK_DIARIZATION_MODEL to the GGUF file");
        let wav = std::env::var_os("OPENSPEEK_DIARIZATION_WAV")
            .expect("Set OPENSPEEK_DIARIZATION_WAV to the three-speaker WAV");
        let data = tempfile::tempdir().unwrap();
        let directory = data.path().join("models/nemotron-3-diarization");
        fs::create_dir_all(&directory).unwrap();
        fs::copy(model, directory.join(MODEL_FILE)).unwrap();
        let service = DiarizationService::new(data.path().to_path_buf(), binary);
        let turns = service.diarize(Path::new(&wav)).unwrap().turns;
        assert!(turns.len() >= 3, "expected at least three turns");
        let speakers: std::collections::HashSet<_> =
            turns.iter().map(|turn| turn.speaker).collect();
        assert_eq!(speakers.len(), 3, "expected three distinct speakers");
    }
}

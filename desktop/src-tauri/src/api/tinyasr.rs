//! Optional, unlinked TinyASR executable. The MIT application talks to an independent
//! CLI through WAV files and JSON Lines; it never loads or links the GPL library.
use super::*;
use crate::asr::{Segment, Transcription};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

pub(super) const ENGINE: &str = "tinyasr-en-ru-uk-int4";
const BASE: &str = "https://huggingface.co/TelegramMessenger/TinyASR/resolve/7a22af6ecb5b28aab96afb92be6b528b079a4d7d/models";
const ASSETS: [(&str, u64, &str); 2] = [
    (
        "en-ru-uk.tzf.gz",
        33400935,
        "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
    ),
    (
        "silero_vad.onnx.gz",
        1936861,
        "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
    ),
];
const DOWNLOAD_ERROR: &str = "Не удалось скачать TinyASR. Проверьте сеть и свободное место.";
const NOT_READY: &str = "Сначала скачайте TinyASR в разделе Настройки → Расшифровка.";
const NO_HELPER: &str =
    "Не установлен или повреждён движок TinyASR. Скачайте его в настройках расшифровки.";

// Release CI embeds the exact platform binary's size and digest into the signed app.
// Never trust a checksum or executable URL supplied by a remote manifest at runtime.
#[derive(Clone)]
struct RuntimeAsset {
    url: String,
    source_url: String,
    size: u64,
    sha256: String,
}
impl RuntimeAsset {
    fn release() -> Option<Self> {
        let asset = Self {
            url: option_env!("SVODKA_TINYASR_RUNTIME_URL")?.to_owned(),
            source_url: option_env!("SVODKA_TINYASR_SOURCE_URL")?.to_owned(),
            size: option_env!("SVODKA_TINYASR_RUNTIME_SIZE")?.parse().ok()?,
            sha256: option_env!("SVODKA_TINYASR_RUNTIME_SHA256")?.to_owned(),
        };
        (asset.url.starts_with("https://github.com/")
            && asset.source_url.starts_with("https://github.com/")
            && (1..=64 * 1024 * 1024).contains(&asset.size)
            && asset.sha256.len() == 64
            && asset.sha256.bytes().all(|b| b.is_ascii_hexdigit()))
        .then_some(asset)
    }
}

pub(super) struct TinyAsr {
    dir: PathBuf,
    status: Mutex<Value>,
    preparing: AtomicBool,
    runtime: Option<RuntimeAsset>,
}

fn hash_matches(path: &Path, size: u64, expected: &str) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if file.metadata().map(|m| m.len()).ok() != Some(size) {
        return false;
    }
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest).is_ok() && format!("{:x}", digest.finalize()) == expected
}

fn executable_file(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o100 == 0 {
            return false;
        }
    }
    true
}

impl TinyAsr {
    pub(super) fn new(data: &Path) -> Self {
        Self {
            dir: data.join("models/tinyasr"),
            status: Mutex::new(json!({"state":"idle"})),
            preparing: AtomicBool::new(false),
            runtime: RuntimeAsset::release(),
        }
    }
    #[cfg(test)]
    pub(super) fn with_test_runtime(data: &Path, url: String, bytes: &[u8]) -> Self {
        let mut service = Self::new(data);
        service.runtime = Some(RuntimeAsset {
            url,
            source_url: "https://github.com/Tseende/svodka".into(),
            size: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        });
        service
    }
    fn helper(&self) -> PathBuf {
        self.dir.join(if cfg!(windows) {
            "svodka-tinyasr-cli.exe"
        } else {
            "svodka-tinyasr-cli"
        })
    }
    fn helper_verified(&self) -> bool {
        match &self.runtime {
            Some(asset) => {
                executable_file(&self.helper())
                    && hash_matches(&self.helper(), asset.size, &asset.sha256)
            }
            // Source/development builds can use a manually installed local binary.
            None => executable_file(&self.helper()),
        }
    }
    fn present(&self) -> bool {
        ASSETS.iter().all(|(name, size, _)| {
            self.dir
                .join(name)
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() == *size)
        })
    }
    fn verified(&self) -> bool {
        ASSETS
            .iter()
            .all(|(name, size, hash)| hash_matches(&self.dir.join(name), *size, hash))
    }
    fn set(&self, value: Value) {
        *self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = value;
    }
    fn snapshot(&self) -> Value {
        let mut result = self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if !self.preparing.load(Ordering::Acquire) && result["state"] != "error" {
            result["state"] = json!(
                if self.present() && self.helper_verified() && self.verified() {
                    "ready"
                } else {
                    "idle"
                }
            );
        }
        result["helper_available"] = json!(self.helper_verified());
        result["runtime_download_available"] = json!(self.runtime.is_some());
        result["source_url"] = json!(self.runtime.as_ref().map(|asset| &asset.source_url));
        result["total_install_bytes"] = json!(
            ASSETS.iter().map(|a| a.1).sum::<u64>() + self.runtime.as_ref().map_or(0, |a| a.size)
        );
        result["model_directory"] = json!(self.dir);
        result
    }
    fn download(&self) -> Result<(), String> {
        // Without a release descriptor, only the explicitly installed local development CLI is supported.
        if self.runtime.is_none() && !self.helper_verified() {
            return Err(NO_HELPER.into());
        }
        fs::create_dir_all(&self.dir).map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        let client = reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        let total: u64 =
            ASSETS.iter().map(|a| a.1).sum::<u64>() + self.runtime.as_ref().map_or(0, |a| a.size);
        let mut completed = 0u64;
        // Fetch the pinned executable first, atomically, before downloading large weights.
        if let Some(asset) = &self.runtime {
            self.download_file(
                &client,
                &asset.url,
                &self.helper(),
                asset.size,
                &asset.sha256,
                completed,
                total,
                true,
            )?;
            completed += asset.size;
        }
        for (name, size, hash) in ASSETS {
            self.download_file(
                &client,
                &format!("{BASE}/{name}"),
                &self.dir.join(name),
                size,
                hash,
                completed,
                total,
                false,
            )?;
            completed += size;
        }
        if !self.helper_verified() || !self.verified() {
            return Err(NOT_READY.into());
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn download_file(
        &self,
        client: &reqwest::blocking::Client,
        url: &str,
        path: &Path,
        size: u64,
        hash: &str,
        completed: u64,
        total: u64,
        executable: bool,
    ) -> Result<(), String> {
        if hash_matches(path, size, hash) && (!executable || executable_file(path)) {
            return Ok(());
        }
        let mut file =
            tempfile::NamedTempFile::new_in(&self.dir).map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        let mut response = client
            .get(url)
            .send()
            .and_then(|r| r.error_for_status())
            .map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        let mut received = 0u64;
        let mut digest = Sha256::new();
        let mut buffer = vec![0u8; 128 * 1024];
        self.set(json!({"state":"downloading","downloaded_bytes":completed,"total_bytes":total,"component":if executable {"runtime"} else {"model"}}));
        loop {
            let n = response
                .read(&mut buffer)
                .map_err(|_| DOWNLOAD_ERROR.to_owned())?;
            if n == 0 {
                break;
            }
            received += n as u64;
            if received > size {
                return Err("Размер файла TinyASR не совпадает.".into());
            }
            file.write_all(&buffer[..n])
                .map_err(|_| DOWNLOAD_ERROR.to_owned())?;
            digest.update(&buffer[..n]);
            self.set(json!({"state":"downloading","downloaded_bytes":completed+received,"total_bytes":total,"component":if executable {"runtime"} else {"model"}}));
        }
        if received != size || format!("{:x}", digest.finalize()) != hash {
            return Err("Контрольная сумма TinyASR не совпадает. Повторите загрузку.".into());
        }
        #[cfg(unix)]
        if executable {
            use std::os::unix::fs::PermissionsExt;
            file.as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))
                .map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        }
        file.as_file()
            .sync_all()
            .map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        file.persist(path).map_err(|_| DOWNLOAD_ERROR.to_owned())?;
        Ok(())
    }
    pub(super) fn transcribe(
        &self,
        ffmpeg: &Path,
        input: &Path,
        stereo: bool,
        lang: &str,
        cancel: &AtomicBool,
    ) -> Result<Transcription, String> {
        if !self.helper_verified() {
            return Err(NO_HELPER.into());
        }
        if !self.verified() {
            return Err(NOT_READY.into());
        }
        if !matches!(lang, "ru" | "en" | "uk") {
            return Err("Язык TinyASR не поддерживается.".into());
        }
        let work =
            tempfile::tempdir().map_err(|_| "Не удалось подготовить временную папку TinyASR.")?;
        let mut segments = Vec::new();
        for channel in 0..if stereo { 2 } else { 1 } {
            if cancel.load(Ordering::Acquire) {
                return Err("Обработка отменена.".into());
            }
            let wav = work.path().join(format!("{channel}.wav"));
            let out = work.path().join(format!("{channel}.jsonl"));
            super::media::extract_wav_cancelable(
                ffmpeg,
                input,
                &wav,
                stereo.then_some(channel),
                cancel,
            )
            .map_err(|_| "Не удалось подготовить аудио для TinyASR.")?;
            let result =
                File::create(&out).map_err(|_| "Не удалось сохранить результат TinyASR.")?;
            let mut command = Command::new(self.helper());
            command
                .arg(self.dir.join(ASSETS[0].0))
                .arg(self.dir.join(ASSETS[1].0))
                .arg(lang)
                .arg(wav)
                .stdin(Stdio::null())
                .stdout(Stdio::from(result))
                .stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            // No shell, no network, no transcript in process logs. Reap the helper even on timeout.
            let mut child = command.spawn().map_err(|_| NO_HELPER.to_owned())?;
            let deadline = Instant::now() + Duration::from_secs(3300);
            loop {
                if cancel.load(Ordering::Acquire) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("Обработка отменена.".into());
                }
                match child.try_wait() {
                    Ok(Some(status)) if status.success() => break,
                    Ok(Some(_)) => return Err("Движок TinyASR не смог распознать аудио.".into()),
                    Ok(None) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(100))
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(
                            "TinyASR: превышено время обработки или движок недоступен.".into()
                        );
                    }
                }
            }
            let reader = BufReader::new(
                File::open(out).map_err(|_| "Не удалось прочитать результат TinyASR.")?,
            );
            for line in reader.lines() {
                let value: Value =
                    serde_json::from_str(&line.map_err(|_| "Ошибка чтения результата TinyASR.")?)
                        .map_err(|_| "Неверный результат TinyASR.")?;
                let (Some(start), Some(end), Some(text)) = (
                    value["start"].as_f64(),
                    value["end"].as_f64(),
                    value["text"].as_str(),
                ) else {
                    return Err("Неверный результат TinyASR.".into());
                };
                if !start.is_finite() || !end.is_finite() || start < 0.0 || end < start {
                    return Err("Неверные отметки времени TinyASR.".into());
                }
                if !text.trim().is_empty() {
                    segments.push(Segment {
                        start,
                        end,
                        text: text.to_owned(),
                        channel: stereo.then_some(channel),
                        speaker: None,
                    });
                }
            }
        }
        Ok(Transcription {
            segments,
            device: "cpu",
            partial: false,
        })
    }
}

pub(super) async fn status(State(state): State<AppState>) -> Json<Value> {
    Json(state.tinyasr.snapshot())
}

pub(super) async fn prepare(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    let service = state.tinyasr.clone();
    if !service.preparing.swap(true, Ordering::AcqRel) {
        service.set(json!({"state":"checking"}));
        tokio::task::spawn_blocking(move || {
            let result = service.download();
            service.set(match result {
                Ok(()) => json!({"state":"ready"}),
                Err(message) => json!({"state":"error","message":message}),
            });
            service.preparing.store(false, Ordering::Release);
        });
    }
    (StatusCode::ACCEPTED, Json(json!({"status":"accepted"})))
}

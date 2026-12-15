use super::*;
use crate::asr::Segment;
use crate::diarization::{Diarization, SpeakerTurn};
use crate::process::run_command;
use axum::extract::Path as RoutePath;
use std::{
    path::PathBuf,
    process::Command,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const NO_SPEECH: &str = "Не удалось расшифровать запись: в ней не найдено речи. Проверьте, что микрофон и системный звук реагируют в «Проверить звук».";
// Allow resuming after the UI's one-hour polling window.
const AUDIO_JOB_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
const FETCHED_JOB_RETENTION: Duration = Duration::from_secs(900);
const UNFETCHED_JOB_RETENTION: Duration = Duration::from_secs(7200);

type AudioResult = ApiResult<(StatusCode, Value)>;

#[derive(Clone, Copy, Default, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum AudioPhase {
    #[default]
    Preparing,
    Transcribing,
    WaitingForSpeakers,
    Formatting,
    Reporting,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum SpeakerProgress {
    Running,
    Done,
    Error,
}

#[derive(Clone, Copy, Default, serde::Serialize)]
struct AudioProgress {
    phase: AudioPhase,
    speakers: Option<SpeakerProgress>,
}

enum AudioJob {
    Running(AudioProgress),
    Finished {
        completed_at: Instant,
        fetched_at: Option<Instant>,
        result: AudioResult,
        progress: AudioProgress,
    },
}

#[derive(Default)]
pub(super) struct AudioJobs(Mutex<HashMap<String, AudioJob>>);

impl AudioJobs {
    fn prune(jobs: &mut HashMap<String, AudioJob>) {
        jobs.retain(|_, job| match job {
            AudioJob::Running(_) => true,
            AudioJob::Finished { fetched_at: Some(fetched), .. } => fetched.elapsed() < FETCHED_JOB_RETENTION,
            AudioJob::Finished { completed_at, .. } => completed_at.elapsed() < UNFETCHED_JOB_RETENTION,
        });
    }

    fn start(&self) -> ApiResult<String> {
        let mut jobs = self.0.lock().map_err(ApiError::internal)?;
        Self::prune(&mut jobs);
        if jobs
            .values()
            .filter(|job| matches!(job, AudioJob::Running(_)))
            .count()
            >= 2
        {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "Дождитесь завершения текущей расшифровки.".into(),
            ));
        }
        if jobs.len() >= 8 {
            let oldest = jobs
                .iter()
                .filter_map(|(id, job)| match job {
                    AudioJob::Finished { fetched_at, completed_at, .. } => {
                        Some((fetched_at.is_none(), fetched_at.unwrap_or(*completed_at), id.clone()))
                    }
                    AudioJob::Running(_) => None,
                })
                .min();
            if let Some((_, _, id)) = oldest {
                jobs.remove(&id);
            }
        }
        let id = Uuid::new_v4().to_string();
        jobs.insert(id.clone(), AudioJob::Running(AudioProgress::default()));
        Ok(id)
    }

    fn update(&self, id: Option<&str>, update: impl FnOnce(&mut AudioProgress)) {
        let Some(id) = id else { return };
        if let Ok(mut jobs) = self.0.lock() {
            if let Some(AudioJob::Running(progress)) = jobs.get_mut(id) {
                update(progress);
            }
        }
    }

    fn finish(&self, id: &str, result: AudioResult) {
        if let Ok(mut jobs) = self.0.lock() {
            if let Some(job) = jobs.get_mut(id) {
                if let AudioJob::Running(progress) = job {
                    *job = AudioJob::Finished { completed_at: Instant::now(), fetched_at: None, result, progress: *progress };
                }
            }
        }
    }

    fn response(&self, id: &str) -> ApiResult<Response> {
        let result = {
            let mut jobs = self.0.lock().map_err(ApiError::internal)?;
            Self::prune(&mut jobs);
            match jobs.get_mut(id) {
                Some(AudioJob::Running(progress)) => Ok((
                    StatusCode::ACCEPTED, json!({"status":"processing","progress":progress}),
                )),
                Some(AudioJob::Finished { result, progress, fetched_at, .. }) => {
                    fetched_at.get_or_insert_with(Instant::now);
                    let (status, mut body) = match result {
                        Ok((status, body)) => (*status, body.clone()),
                        Err(error) => (error.0, json!({"detail":error.1})),
                    };
                    if let Some(fields) = body.as_object_mut() {
                        fields.insert("progress".into(), json!(progress));
                    }
                    Ok((status, body))
                }
                None => Err(ApiError::not_found(
                    "Задача расшифровки не найдена. Запустите её снова.",
                )),
            }
        };
        let mut response = match result {
            Ok((status, body)) => (status, Json(body)).into_response(),
            Err(error) => error.into_response(),
        };
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        Ok(response)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiarizationMode {
    Mixed,
    CallStereo,
}

impl DiarizationMode {
    fn is_call_stereo(self) -> bool {
        self == Self::CallStereo
    }
}

struct Transcript {
    segments: Vec<Segment>,
    engine: String,
    used_mode: &'static str,
    models: Vec<String>,
    fallback: Option<String>,
    cost: Option<f64>,
    device: Option<&'static str>,
    partial: bool,
}

pub(super) async fn analyze_audio(
    State(state): State<AppState>,
    form: Multipart,
) -> ApiResult<Response> {
    let (fields, upload) = read_audio_upload(form).await?;
    analyze_uploaded_audio(state, fields, upload, None)
        .await
        .map(|(status, body)| (status, Json(body)).into_response())
}

pub(super) async fn start_audio_job(
    State(state): State<AppState>,
    form: Multipart,
) -> ApiResult<impl IntoResponse> {
    let (fields, upload) = read_audio_upload(form).await?;
    queue_audio_job(state, fields, upload)
}

pub(super) async fn start_recording_job(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Json(fields): Json<Fields>,
) -> ApiResult<impl IntoResponse> {
    let file = super::recording_file(&state, id).await?;
    queue_audio_job(state, fields, Upload { name: "recording.wav".into(), file })
}

fn queue_audio_job(state: AppState, fields: Fields, upload: Upload) -> ApiResult<impl IntoResponse> {
    let jobs = state.audio_jobs.clone();
    let id = jobs.start()?;
    let worker_id = id.clone();
    tokio::spawn(async move {
        let work = analyze_uploaded_audio(state, fields, upload, Some(worker_id.clone()));
        run_audio_job(&jobs, &worker_id, work, AUDIO_JOB_TIMEOUT).await;
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"job_id":id}))))
}

async fn run_audio_job(
    jobs: &AudioJobs,
    id: &str,
    work: impl std::future::Future<Output = AudioResult> + Send + 'static,
    limit: Duration,
) {
    // Drop the async workflow on timeout. Already running blocking workers
    // have their own process deadlines and cannot overwrite a finished job.
    let result = tokio::spawn(tokio::time::timeout(limit, work)).await;
    jobs.finish(id, match result {
        Ok(Ok(response)) => response,
        Ok(Err(_)) => Err(ApiError(
            StatusCode::GATEWAY_TIMEOUT,
            "Истекло время обработки аудио. Повторите попытку с более короткой записью.".into(),
        )),
        Err(error) => Err(ApiError::internal(error)),
    });
}

pub(super) async fn audio_job_status(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Response> {
    state.audio_jobs.response(&id)
}

async fn read_audio_upload(form: Multipart) -> ApiResult<(Fields, Upload)> {
    let (fields, upload) = read_form(form, MAX_UPLOAD).await?;
    let upload = upload
        .filter(|u| !u.name.is_empty())
        .ok_or_else(|| ApiError::bad_request("No file provided"))?;
    let extension = Path::new(&upload.name)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ![
        "ogg", "oga", "opus", "mp3", "wav", "m4a", "aac", "flac", "webm", "mp4", "mov", "m4v",
        "avi", "mkv", "mka", "aiff", "aif", "caf",
    ]
    .contains(&extension.as_str())
    {
        return Err(ApiError::bad_request("Формат файла не поддерживается. Выберите аудио или видео, например WAV, M4A, MP3, MP4 или MOV."));
    }
    Ok((fields, upload))
}

async fn analyze_uploaded_audio(state: AppState, fields: Fields, upload: Upload, job_id: Option<String>) -> AudioResult {
    let update = |change: fn(&mut AudioProgress)| state.audio_jobs.update(job_id.as_deref(), change);
    let mode = value(&fields, "transcription_mode", "local");
    let layout = value(&fields, "speaker_layout", "mixed");
    if !["local", "cloud"].contains(&mode) {
        return Err(ApiError::bad_request("Invalid transcription mode"));
    }
    if !["mixed", "rm_left_employee_right"].contains(&layout) {
        return Err(ApiError::bad_request("Invalid speaker layout"));
    }
    let stereo = layout != "mixed";
    let only = flag(&fields, "transcribe_only")?;
    let is_call = value(&fields, "source_kind", "") == "call_recording";
    let participant_count = if is_call {
        value(&fields, "participant_count", "2")
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|count| (1..=100).contains(count))
            .unwrap_or(2)
    } else {
        0
    };
    let config = state.settings.config()?;
    if mode == "cloud" && config.provider.openrouter_api_key.is_empty() {
        return Err(ApiError::bad_request("Для облачной расшифровки подключите OpenRouter."));
    }
    let report = if only {
        None
    } else {
        Some(ReportRequest::from_fields(&state, &fields, &config).await?)
    };
    let start = Instant::now();
    let upload = Arc::new(upload);
    let dictation = value(&fields, "source_kind", "") == "dictation";
    let diarization_mode = if dictation {
        None
    } else if !is_call {
        Some(DiarizationMode::Mixed)
    } else if participant_count >= 3 {
        Some(if stereo {
            DiarizationMode::CallStereo
        } else {
            DiarizationMode::Mixed
        })
    } else {
        None
    };
    update(|progress| progress.phase = AudioPhase::Transcribing);
    let diarization = diarization_mode.map(|mode| {
        let service = state.diarization.clone();
        let ffmpeg = state.ffmpeg.clone();
        let upload = upload.clone();
        let channel = mode.is_call_stereo().then_some(1);
        let jobs = state.audio_jobs.clone();
        let job_id = job_id.clone();
        let task = tokio::task::spawn_blocking(move || -> Result<(Diarization, f64), String> {
            jobs.update(job_id.as_deref(), |progress| progress.speakers = Some(SpeakerProgress::Running));
            let run = (|| {
                let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                let wav = dir.path().join("diarization.wav");
                extract_wav(&ffmpeg, upload.file.path(), &wav, channel)?;
                let started = Instant::now();
                let diarization = service.diarize(&wav)?;
                Ok((diarization, started.elapsed().as_secs_f64()))
            })();
            jobs.update(job_id.as_deref(), |progress| {
                progress.speakers = Some(match &run {
                    Ok((result, _)) if !result.turns.is_empty() => SpeakerProgress::Done,
                    _ => SpeakerProgress::Error,
                });
            });
            run
        });
        (mode, task)
    });
    let mut result = if mode == "cloud" {
        match cloud(
            &state,
            upload.clone(),
            stereo,
            &config.transcription_model,
            &config.provider.openrouter_api_key,
        )
        .await
        {
            Ok(result) => result,
            Err((reason, models)) => {
                log::warn!("Cloud transcription failed; switching to local transcription");
                let mut local = local(&state, upload.clone(), stereo).await.map_err(|e| ApiError::invalid(format!("Облачная расшифровка не удалась: {reason} Локальная расшифровка тоже не удалась: {e}")))?;
                local.fallback = Some(reason);
                local.models = models;
                local.models.push(local.engine.clone());
                local.used_mode = "local_fallback";
                local
            }
        }
    } else {
        local(&state, upload.clone(), stereo)
            .await
            .map_err(|error| {
                log::warn!("Local audio transcription failed: {error}");
                ApiError::invalid(error)
            })?
    };
    result.segments.retain(|s| !s.text.trim().is_empty());
    if result.segments.is_empty() {
        log::warn!("Audio transcription completed without speech");
        return Err(ApiError::invalid(NO_SPEECH));
    }
    result.segments.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });
    if stereo {
        result.segments = deduplicate(result.segments);
    }
    if diarization.is_some() {
        update(|progress| progress.phase = AudioPhase::WaitingForSpeakers);
    }
    let (diarization_status, diarization_reason, diarization_result, diarization_elapsed) =
        match diarization {
            None => ("disabled", None, None, None),
            Some((mode, task)) => match task.await {
                Ok(Ok((result, elapsed))) if !result.turns.is_empty() => {
                    ("applied", None, Some((mode, result)), Some(elapsed))
                }
                Ok(Ok((_, elapsed))) => (
                    "empty",
                    Some("Диаризация не нашла говорящих.".to_owned()),
                    None,
                    Some(elapsed),
                ),
                Ok(Err(reason)) => ("failed", Some(reason), None, None),
                Err(error) => ("failed", Some(error.to_string()), None, None),
            },
        };
    let diarized = diarization_status == "applied";
    state.audio_jobs.update(job_id.as_deref(), |progress| {
        progress.phase = AudioPhase::Formatting;
        if diarization_mode.is_some() && !diarized {
            progress.speakers = Some(SpeakerProgress::Error);
        }
    });
    if let Some((mode, run)) = &diarization_result {
        attribute_speakers(&mut result.segments, &run.turns, *mode);
    }
    let mut warnings = Vec::new();
    if result.partial {
        warnings.push("Часть аудио не удалось расшифровать. Доступный текст сохранён.".into());
    }
    let diarization_backend = diarization_result.as_ref().map(|(_, run)| run.device);
    // The dictionary fixes the text after recognition: GigaAM takes no prompt, so this
    // is the only place a saved term can be applied. Exact replacements only.
    let dictionary = state.glossary.load();
    if !dictionary.is_empty() {
        let replacements = crate::glossary::Replacements::new(&dictionary);
        for segment in &mut result.segments {
            segment.text = replacements.apply(&segment.text);
        }
    }
    if crate::asr::gpu_device().is_some() && result.device == Some("cpu") {
        warnings.push(
            "GigaAM: графический ускоритель недоступен. Распознавание выполнено на ЦП.".into(),
        );
    }
    if crate::diarization::gpu_device().is_some() && diarization_backend == Some("cpu") {
        warnings
            .push("Nemotron: графический ускоритель недоступен. Говорящие разделены на ЦП.".into());
    }
    if stereo {
        for (c, message) in [
            (0, "Нет речи в канале микрофона."),
            (1, "Нет речи в канале системного звука."),
        ] {
            if !result.segments.iter().any(|s| s.channel == Some(c)) {
                warnings.push(message.to_owned());
            }
        }
    }
    if diarization_mode.is_some() && !diarized {
        warnings.push("Не удалось разделить говорящих.".to_owned());
    }
    if is_call && stereo && participant_count > 9 {
        warnings.push(
            "Модель различает до восьми удалённых голосов: часть участников может остаться без отдельных меток."
                .to_owned(),
        );
    }
    if should_correct_audio(&fields, &config.provider)? {
        match correct_audio_segments(&config.provider, &result.segments).await {
            Ok(corrected) => {
                for (segment, text) in result.segments.iter_mut().zip(corrected) {
                    segment.text = text;
                }
            }
            Err(_) => warnings.push("Не удалось исправить текст. Сохранена исходная расшифровка.".into()),
        }
    }
    let cues: Vec<_> = if result.segments.len() <= crate::export::MAX_SEGMENTS {
        let cues: Vec<_> = result.segments.iter()
            .filter_map(crate::export::Cue::from_segment)
            .collect();
        if cues.len() < result.segments.len() {
            warnings.push("У некоторых фрагментов нет точных таймкодов. Они доступны в текстовой расшифровке.".into());
        }
        cues
    } else {
        warnings.push("Слишком много фрагментов для сохранения таймкодов.".into());
        Vec::new()
    };
    if stereo || diarized {
        let mut merged: Vec<Segment> = Vec::new();
        for segment in result.segments.drain(..) {
            if let Some(previous) = merged.last_mut() {
                let same_speaker = if diarized {
                    previous.speaker.is_some() && previous.speaker == segment.speaker
                } else {
                    true
                };
                if previous.channel == segment.channel
                    && same_speaker
                    && segment.start - previous.end <= 2.5
                {
                    previous.end = previous.end.max(segment.end);
                    previous.text = format!("{} {}", previous.text.trim(), segment.text.trim());
                    continue;
                }
            }
            merged.push(segment);
        }
        result.segments = merged;
    }
    let labelled = stereo || diarized;
    let transcript = result
        .segments
        .iter()
        .map(|s| {
            let text = s.text.trim();
            if !labelled {
                return text.to_owned();
            }
            let label = s.speaker.as_deref().or_else(|| {
                stereo.then_some(if s.channel == Some(0) {
                    "Микрофон"
                } else {
                    "Системный звук"
                })
            });
            let t = s.start.max(0.0) as u64;
            match label {
                Some(label) => format!(
                    "[{:02}:{:02}:{:02}] {}: {}",
                    t / 3600,
                    t / 60 % 60,
                    t % 60,
                    label,
                    text
                ),
                None => format!(
                    "[{:02}:{:02}:{:02}] {}",
                    t / 3600,
                    t / 60 % 60,
                    t % 60,
                    text
                ),
            }
        })
        .collect::<Vec<_>>()
        .join(if dictation { " " } else { "\n" });
    // Near-miss words for review. Nothing is changed here: the user decides whether a
    // short abbreviation really is the dictionary term.
    let segments = std::mem::take(&mut result.segments);
    let suggestions = tokio::task::spawn_blocking(move || {
        crate::glossary::suggest(segments.iter().map(|segment| segment.text.as_str()), &dictionary)
            .into_iter()
            .map(|(found, correct)| json!({"found": found, "suggested": correct}))
            .collect::<Vec<_>>()
    })
    .await
    .map_err(ApiError::internal)?;
    let stats = crate::stats::summary(&cues);
    let attribution = if diarized {
        if diarization_result
            .as_ref()
            .is_some_and(|(mode, _)| *mode == DiarizationMode::CallStereo)
        {
            "diarization_channels"
        } else {
            "diarization"
        }
    } else if stereo {
        "channel_based"
    } else {
        "mixed"
    };
    let speakers = diarization_result.as_ref().map(|(_, run)| {
        run.turns
            .iter()
            .map(|turn| turn.speaker)
            .max()
            .map_or(0, |max| max + 1)
    });
    let metadata = json!({
        "transcription_partial":result.partial, "original_filename":upload.name, "transcription_requested_mode":mode,
        "transcription_used_mode":result.used_mode, "transcription_engine":result.engine,
        "transcription_elapsed_seconds":(start.elapsed().as_secs_f64()*1000.0).round()/1000.0,
        "transcription_cost_usd":result.cost, "transcription_fallback_reason":result.fallback,
        "speaker_attribution":attribution,
        "diarization_status":diarization_status,
        "diarization_failure_reason":diarization_reason,
        "diarization_model":if diarized { diarization_mode.map(|_| state.diarization.model_name()) } else { None },
        "diarization_speakers":speakers,
        "diarization_elapsed_seconds":diarization_elapsed,
        "diarization_backend":diarization_backend,
        "gigaam_backend":result.device,
        "transcription_models_used":result.models.join(", ")
    });
    if let Some(report) = report {
        update(|progress| progress.phase = AudioPhase::Reporting);
        match report.execute(&config, &transcript).await {
            Ok(execution) => {
                let mut combined = report.metadata(&execution);
                combined
                    .as_object_mut()
                    .unwrap()
                    .extend(metadata.as_object().unwrap().clone());
                let mut all_warnings = report_warnings(&execution);
                all_warnings.extend(warnings);
                Ok((
                    StatusCode::OK,
                    json!({"status":"success", "transcription":transcript, "analysis":execution.content, "segments":cues, "stats":stats, "suggestions":suggestions, "warnings":all_warnings, "metadata":combined}),
                ))
            }
            Err(error) => Ok((
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"status":"transcribed", "detail":error.1, "transcription":transcript, "segments":cues, "stats":stats, "suggestions":suggestions, "warnings":warnings, "metadata":metadata}),
            )),
        }
    } else {
        Ok((
            StatusCode::OK,
            json!({"status":"success", "transcription":transcript, "segments":cues, "stats":stats, "suggestions":suggestions, "warnings":warnings, "metadata":metadata}),
        ))
    }
}

fn should_correct_audio(fields: &Fields, provider: &providers::ProviderSettings) -> ApiResult<bool> {
    Ok(value(fields, "source_kind", "") != "dictation"
        && flag(fields, "cleanup_transcript")?
        && (!provider.deepseek_api_key.trim().is_empty()
            || !provider.openrouter_api_key.trim().is_empty()))
}

// Apply the edit atomically. Numbered turns let us reject a merged, missing
// or reordered line before changing the transcript, subtitles or report input.
async fn correct_audio_segments(
    provider: &providers::ProviderSettings,
    segments: &[Segment],
) -> Result<Vec<String>, String> {
    let mut corrected = Vec::with_capacity(segments.len());
    for chunk in segments.chunks(32) {
        let input = chunk
            .iter()
            .enumerate()
            .map(|(i, segment)| format!("[{}] {}", i + 1, segment.text.split_whitespace().collect::<Vec<_>>().join(" ")))
            .collect::<Vec<_>>()
            .join("\n");
        let result = providers::cleanup_transcript(provider, &input).await?;
        corrected.extend(parse_corrected_lines(&result, chunk.len())?);
    }
    Ok(corrected)
}

fn parse_corrected_lines(content: &str, expected: usize) -> Result<Vec<String>, String> {
    if content.lines().count() != expected {
        return Err("Изменилось число реплик.".into());
    }
    content
        .lines()
        .enumerate()
        .map(|(i, line)| {
            line.strip_prefix(&format!("[{}] ", i + 1))
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| "Изменился порядок реплик или пропал текст.".into())
        })
        .collect()
}

fn extract_wav(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    channel: Option<usize>,
) -> Result<(), String> {
    const FAILURE: &str = "Не удалось подготовить аудио для диаризации.";
    let mut command = Command::new(ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args(["-map", "0:a:0", "-vn"]);
    if let Some(channel) = channel {
        command.args(["-af", &format!("pan=mono|c0=c{channel}")]);
    } else {
        command.args(["-ac", "1"]);
    }
    command
        .args(["-ar", "16000", "-c:a", "pcm_s16le"])
        .arg(output);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let status = run_command(&mut command, Duration::from_secs(1800), FAILURE)?;
    if status.success() {
        Ok(())
    } else {
        Err(FAILURE.into())
    }
}

/// Attach a speaker to an ASR segment only when one diarization turn clearly
/// dominates. A segment that straddles a speaker change stays explicitly
/// unlabelled instead of inventing a role.
fn attribute_speakers(segments: &mut [Segment], turns: &[SpeakerTurn], mode: DiarizationMode) {
    let mut turns: Vec<_> = turns.iter().collect();
    turns.sort_by(|a, b| a.start.total_cmp(&b.start));
    // Prefix maxima account for overlapping turns with different end times.
    let latest_ends: Vec<_> = turns.iter().scan(f64::NEG_INFINITY, |end, turn| {
        *end = end.max(turn.end);
        Some(*end)
    }).collect();
    for segment in segments {
        if mode == DiarizationMode::CallStereo && segment.channel == Some(0) {
            segment.speaker = Some("Микрофон".to_owned());
            continue;
        }
        let duration = (segment.end - segment.start).max(0.001);
        let mut overlaps: Vec<(usize, f64)> = Vec::new();
        let first = latest_ends.partition_point(|end| *end <= segment.start);
        for turn in turns[first..].iter().take_while(|turn| turn.start < segment.end) {
            let overlap = segment.end.min(turn.end) - segment.start.max(turn.start);
            if overlap <= 0.0 {
                continue;
            }
            if let Some((_, value)) = overlaps
                .iter_mut()
                .find(|(speaker, _)| *speaker == turn.speaker)
            {
                *value += overlap;
            } else {
                overlaps.push((turn.speaker, overlap));
            }
        }
        overlaps.sort_by(|a, b| b.1.total_cmp(&a.1));
        segment.speaker = match overlaps.first() {
            Some(&(speaker, best)) => {
                let second = overlaps.get(1).map_or(0.0, |(_, value)| *value);
                let dominant = best >= 0.15
                    && best / duration >= 0.5
                    && (second == 0.0 || best >= second * 1.25 || best - second >= duration * 0.2);
                if dominant {
                    Some(match mode {
                        DiarizationMode::Mixed => {
                            format!("Участник {}", speaker + 1)
                        }
                        DiarizationMode::CallStereo => {
                            format!("Собеседник {}", speaker + 1)
                        }
                    })
                } else {
                    Some("Говорящий не определён".to_owned())
                }
            }
            None => Some("Говорящий не определён".to_owned()),
        };
    }
}

async fn local(
    state: &AppState,
    upload: Arc<Upload>,
    stereo: bool,
) -> Result<Transcript, String> {
    let asr = state.asr.clone();
    let engine = asr.engine().to_string();
    let transcription =
        tokio::task::spawn_blocking(move || asr.transcribe(upload.file.path(), stereo))
            .await
            .map_err(|e| e.to_string())??;
    Ok(Transcript {
        segments: transcription.segments,
        engine: engine.clone(),
        used_mode: "local",
        models: vec![engine],
        fallback: None,
        cost: None,
        device: Some(transcription.device),
        partial: transcription.partial,
    })
}

async fn cloud(
    state: &AppState,
    upload: Arc<Upload>,
    stereo: bool,
    model: &str,
    key: &str,
) -> Result<Transcript, (String, Vec<String>)> {
    if key.is_empty() {
        return Err((
            "Не настроен ключ OpenRouter для облачной расшифровки.".into(),
            vec![],
        ));
    }
    let dir = Arc::new(tempfile::tempdir().map_err(|e| (e.to_string(), vec![]))?);
    let ffmpeg = state.ffmpeg.clone();
    let work_dir = dir.clone();
    let channels = if stereo { 2 } else { 1 };
    type Chunks = Vec<(PathBuf, f64)>;
    let lists = tokio::task::spawn_blocking(move || {
        (0..channels).map(|channel| -> Result<Chunks, String> {
            let folder = work_dir.path().join(channel.to_string());
            std::fs::create_dir(&folder).map_err(|e| e.to_string())?;
            let manifest = folder.join("chunks.csv");
            let mut cmd = Command::new(&ffmpeg);
            cmd.args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
                .arg(upload.file.path())
                .args(["-map", "0:a:0", "-vn"]);
            if stereo {
                cmd.args(["-af", &format!("pan=mono|c0=c{channel}")]);
            }
            cmd.args([
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "libmp3lame",
                "-b:a",
                "48k",
                "-f",
                "segment",
                "-segment_time",
                "900",
                "-segment_format",
                "mp3",
                "-segment_list",
            ])
            .arg(&manifest)
            .args(["-segment_list_type", "csv", "-reset_timestamps", "1"])
            .arg(folder.join("chunk-%03d.mp3"));
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            run_ffmpeg(&mut cmd)?;
            let content = std::fs::read_to_string(manifest).map_err(|e| e.to_string())?;
            let mut chunks = Vec::new();
            for line in content.lines() {
                let mut fields = line.split(',');
                let name = fields.next().unwrap_or("").trim_matches('"');
                let offset = fields
                    .next()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(chunks.len() as f64 * 900.0);
                if !name.is_empty() {
                    chunks.push((folder.join(name), offset));
                }
            }
            if chunks.is_empty() {
                return Err("Не удалось извлечь аудиодорожку для облачной расшифровки.".into());
            }
            Ok(chunks)
        }).collect::<Vec<_>>()
    })
    .await
    .map_err(|error| (error.to_string(), vec![]))?;
    let alternative = if model == settings::WHISPER_MODELS[0] {
        settings::WHISPER_MODELS[1]
    } else {
        settings::WHISPER_MODELS[0]
    };
    let mut model_state = CloudModelState::new(model, alternative);
    let mut segments: Vec<(Segment, bool)> = Vec::new();
    let mut cost = 0.0;
    let mut channel_error = None;
    for (channel, list) in lists.into_iter().enumerate() {
        let result = async {
            for (path, offset) in list? {
                let bytes = tokio::fs::read(path).await.map_err(|error| error.to_string())?;
                let payload = cloud_with_fallback(
                    &state.client, TRANSCRIPTIONS_URL, key, &bytes, &mut model_state,
                ).await?;
                cost += payload["usage"]["cost"].as_f64().unwrap_or(0.0);
                segments.extend(parse_segments(&payload, offset, stereo.then_some(channel)));
            }
            Ok::<_, String>(())
        }.await;
        if let Err(error) = result {
            log::warn!("Cloud transcription channel {channel} was incomplete: {error}");
            channel_error = Some(error);
        }
    }
    let segments = filter_whisper(segments);
    let partial = channel_error.is_some();
    if segments.is_empty() {
        if let Some(error) = channel_error {
            return Err((error, model_state.models));
        }
    }
    Ok(Transcript {
        segments,
        engine: model_state.active,
        used_mode: "cloud",
        models: model_state.models,
        fallback: model_state.fallback,
        cost: Some(cost),
        device: None,
        partial,
    })
}

const TRANSCRIPTIONS_URL: &str = "https://openrouter.ai/api/v1/audio/transcriptions";

fn parse_segments(payload: &Value, offset: f64, channel: Option<usize>) -> Vec<(Segment, bool)> {
    let mut chunk_segments = Vec::new();
    if let Some(items) = payload["segments"].as_array() {
        for item in items {
            let text = item["text"].as_str().unwrap_or("").trim();
            if !text.is_empty() {
                chunk_segments.push((
                    Segment {
                        start: offset + item["start"].as_f64().unwrap_or(0.0),
                        end: offset + item["end"].as_f64().unwrap_or(0.0),
                        text: text.into(),
                        channel,
                        speaker: None,
                    },
                    item["no_speech_prob"].as_f64().is_some_and(|v| v >= 0.6)
                        || item["avg_logprob"].as_f64().is_some_and(|v| v <= -1.0),
                ));
            }
        }
    }
    if chunk_segments.is_empty() {
        let text = payload["text"].as_str().unwrap_or("").trim();
        if !text.is_empty() {
            chunk_segments.push((
                Segment {
                    start: offset,
                    end: offset + payload["duration"].as_f64().unwrap_or(0.0),
                    text: text.into(),
                    channel,
                    speaker: None,
                },
                false,
            ));
        }
    }
    chunk_segments
}

fn run_ffmpeg(command: &mut Command) -> Result<(), String> {
    const FAILURE: &str = "Не удалось подготовить аудио для облачной расшифровки.";
    let status = run_command(command, Duration::from_secs(600), FAILURE)?;
    if status.success() {
        Ok(())
    } else {
        Err(FAILURE.into())
    }
}

struct CloudModelState<'a> {
    active: String,
    alternative: &'a str,
    models: Vec<String>,
    fallback: Option<String>,
}

impl<'a> CloudModelState<'a> {
    fn new(model: &str, alternative: &'a str) -> Self {
        Self {
            active: model.to_owned(),
            alternative,
            models: vec![model.to_owned()],
            fallback: None,
        }
    }
}

async fn cloud_with_fallback(
    client: &reqwest::Client,
    url: &str,
    key: &str,
    bytes: &[u8],
    state: &mut CloudModelState<'_>,
) -> Result<Value, String> {
    match cloud_chunk(client, url, key, &state.active, bytes).await {
        Ok(payload) => Ok(payload),
        Err(reason) if state.active != state.alternative => {
            state.fallback = Some(reason);
            state.active = state.alternative.to_owned();
            state.models.push(state.active.clone());
            cloud_chunk(client, url, key, &state.active, bytes).await
        }
        Err(reason) => Err(reason),
    }
}

async fn cloud_chunk(
    client: &reqwest::Client,
    url: &str,
    key: &str,
    model: &str,
    bytes: &[u8],
) -> Result<Value, String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    for attempt in 0..4 {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err("Истекло время ожидания облачной расшифровки.".into());
        }
        let mut delay = [2.0_f64, 5.0, 10.0][attempt.min(2)];
        let part = reqwest::multipart::Part::bytes(bytes.to_vec())
            .file_name("audio.mp3")
            .mime_str("audio/mpeg")
            .map_err(|e| e.to_string())?;
        let form = reqwest::multipart::Form::new()
            .part("file", part)
            .text("model", model.to_owned())
            .text("language", "ru")
            .text("response_format", "verbose_json")
            .text("timestamp_granularities[]", "segment");
        match client
            .post(url)
            .timeout(remaining.min(Duration::from_secs(150)))
            .bearer_auth(key)
            .multipart(form)
            .send()
            .await
        {
            Ok(response) if response.status().is_success() => {
                return response
                    .json::<Value>()
                    .await
                    .map_err(|_| "Некорректный ответ облачной расшифровки.".into())
            }
            Ok(response) => {
                let status = response.status();
                if attempt == 3 || ![429, 502, 503, 504].contains(&status.as_u16()) {
                    return Err(format!(
                        "Облачная расшифровка недоступна (HTTP {}).",
                        status.as_u16()
                    ));
                }
                if let Some(seconds) = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v > 0.0)
                {
                    delay = seconds.min(30.0);
                }
            }
            Err(_) if attempt == 3 => {
                return Err("Не удалось подключиться к облачной расшифровке.".into())
            }
            Err(_) => (),
        }
        tokio::time::sleep_until(deadline.min(tokio::time::Instant::now() + Duration::from_secs_f64(delay))).await;
    }
    Err("Облачная расшифровка недоступна.".into())
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn filter_whisper(mut segments: Vec<(Segment, bool)>) -> Vec<Segment> {
    const HARD: &[&str] = &[
        "продолжение следует",
        "продолжение в следующей серии",
        "спасибо за просмотр",
        "подписывайтесь на канал",
        "не забудьте подписаться",
        "ставьте лайки и подписывайтесь",
        "субтитры",
        "субтитры сделал dimatorzok",
        "субтитры делал dimatorzok",
        "субтитры создавал dimatorzok",
        "редактор субтитров а синецкая корректор а егорова",
    ];
    const AMBIGUOUS: &[&str] = &["спасибо", "да", "ага", "угу", "так"];
    segments.sort_by(|a, b| {
        a.0.start
            .total_cmp(&b.0.start)
            .then_with(|| a.0.end.total_cmp(&b.0.end))
    });
    segments
        .iter()
        .filter_map(|(segment, silent)| {
            let text = normalize(&segment.text);
            if text.is_empty() || HARD.contains(&text.as_str()) {
                return None;
            }
            if segment.channel.is_some() && AMBIGUOUS.contains(&text.as_str()) {
                let repeated = segments
                    .iter()
                    .filter(|(other, _)| {
                        other.channel == segment.channel && normalize(&other.text) == text
                    })
                    .count()
                    >= 3;
                let responds = segments.iter().any(|(other, _)| {
                    other.channel != segment.channel
                        && other.end <= segment.start + 0.5
                        && segment.start - other.end <= 3.0
                });
                if !responds && (repeated || *silent) {
                    return None;
                }
            }
            Some(segment.clone())
        })
        .collect()
}

fn similarity(a: &str, b: &str) -> f64 {
    let left: Vec<char> = a.chars().collect();
    let right: Vec<char> = b.chars().collect();
    if left.is_empty() && right.is_empty() {
        return 1.0;
    }
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, ca) in left.iter().enumerate() {
        let mut current = vec![i + 1];
        for (j, cb) in right.iter().enumerate() {
            current.push(
                (previous[j + 1] + 1)
                    .min(current[j] + 1)
                    .min(previous[j] + usize::from(ca != cb)),
            );
        }
        previous = current;
    }
    1.0 - previous[right.len()] as f64 / left.len().max(right.len()) as f64
}

fn deduplicate(segments: Vec<Segment>) -> Vec<Segment> {
    let mut kept: Vec<(Segment, String)> = Vec::new();
    for segment in segments {
        let normalized = normalize(&segment.text);
        let duplicate =
            if normalized.chars().count() >= 12 && normalized.split_whitespace().count() >= 2 {
                (kept.len().saturating_sub(6)..kept.len()).find(|&index| {
                    let (other, other_normalized) = &kept[index];
                    other.channel != segment.channel
                        && segment.start <= other.end + 2.0
                        && other.start <= segment.end + 2.0
                        && similarity(&normalized, other_normalized) >= 0.82
                })
            } else {
                None
            };
        match duplicate {
            Some(index) if segment.channel == Some(1) => kept[index] = (segment, normalized),
            Some(_) => (),
            None => kept.push((segment, normalized)),
        }
    }
    kept.sort_by(|(a, _), (b, _)| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
    });
    kept.into_iter().map(|(segment, _)| segment).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_cleanup_accepts_calls_and_files_without_requiring_a_report() {
        let configured = providers::ProviderSettings {
            openrouter_api_key: "test-key".into(),
            ..Default::default()
        };
        let mut fields = Fields::from([
            ("transcribe_only".into(), "true".into()),
            ("cleanup_transcript".into(), "true".into()),
        ]);
        assert_eq!(should_correct_audio(&fields, &configured).ok(), Some(true));
        fields.insert("source_kind".into(), "call_recording".into());
        assert_eq!(should_correct_audio(&fields, &configured).ok(), Some(true));
        assert_eq!(should_correct_audio(&fields, &Default::default()).ok(), Some(false));
        fields.insert("source_kind".into(), "dictation".into());
        assert_eq!(should_correct_audio(&fields, &configured).ok(), Some(false));
        fields.remove("source_kind");
        fields.insert("cleanup_transcript".into(), "false".into());
        assert_eq!(should_correct_audio(&fields, &configured).ok(), Some(false));
    }

    #[test]
    fn transcript_cleanup_rejects_changed_or_missing_line_numbers() {
        assert_eq!(
            parse_corrected_lines("[1] В общем, да.\n[2] …", 2).unwrap(),
            vec!["В общем, да.", "…"],
        );
        assert!(parse_corrected_lines("[2] В общем, да.\n[1] …", 2).is_err());
        assert!(parse_corrected_lines("[1] В общем, да.", 2).is_err());
        assert!(parse_corrected_lines("[1] В общем, да.\n[2]  ", 2).is_err());
    }

    #[test]
    fn audio_job_keeps_speaker_progress_separate_and_retains_it_on_completion() {
        let jobs = AudioJobs::default();
        let id = jobs.start().unwrap();
        jobs.update(Some(&id), |progress| progress.phase = AudioPhase::Transcribing);
        jobs.update(Some(&id), |progress| progress.speakers = Some(SpeakerProgress::Done));
        assert!(matches!(
            jobs.0.lock().unwrap().get(&id),
            Some(AudioJob::Running(AudioProgress {
                phase: AudioPhase::Transcribing, speakers: Some(SpeakerProgress::Done),
            })),
        ));
        jobs.update(Some(&id), |progress| progress.phase = AudioPhase::Reporting);
        jobs.finish(&id, Ok((StatusCode::OK, json!({"status":"success"}))));
        assert!(matches!(
            jobs.0.lock().unwrap().get(&id),
            Some(AudioJob::Finished { progress: AudioProgress {
                phase: AudioPhase::Reporting, speakers: Some(SpeakerProgress::Done),
            }, .. }),
        ));
    }
    #[test]
    fn stalled_job_releases_capacity_and_returns_a_terminal_error() {
        tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap().block_on(async {
            let jobs = AudioJobs::default();
            let id = jobs.start().unwrap();
            let other = jobs.start().unwrap();
            assert!(jobs.start().is_err());
            run_audio_job(&jobs, &id, std::future::pending(), Duration::from_millis(1)).await;
            jobs.finish(&id, Ok((StatusCode::OK, json!({}))));
            assert_eq!(jobs.response(&id).unwrap().status(), StatusCode::GATEWAY_TIMEOUT);
            assert_eq!(jobs.response(&other).unwrap().status(), StatusCode::ACCEPTED);
            assert!(jobs.start().is_ok());
        });
    }

    #[test]
    fn unread_results_do_not_block_new_audio_jobs() {
        let jobs = AudioJobs::default();
        let running = jobs.start().unwrap();
        let mut finished = Vec::new();
        for _ in 0..7 {
            let id = jobs.start().unwrap();
            jobs.finish(&id, Ok((StatusCode::OK, json!({}))));
            finished.push(id);
        }
        let _ = jobs.response(&finished[3]).unwrap();
        jobs.start().unwrap();
        let cache = jobs.0.lock().unwrap();
        assert_eq!(cache.len(), 8);
        assert!(cache.contains_key(&running));
        assert!(!cache.contains_key(&finished[3]));
        drop(cache);
        jobs.finish(&running, Ok((StatusCode::OK, json!({}))));
        jobs.start().unwrap();
        assert!(!jobs.0.lock().unwrap().contains_key(&finished[0]));
    }

    fn segment(text: &str, channel: Option<usize>, start: f64, end: f64) -> Segment {
        Segment {
            start,
            end,
            text: text.into(),
            channel,
            speaker: None,
        }
    }
    #[test]
    fn whisper_filter_retains_real_short_reply_and_removes_silence() {
        let items = vec![
            (segment("Спасибо за просмотр!", Some(0), 0.0, 1.0), false),
            (segment("Как дела?", Some(1), 2.0, 3.0), false),
            (segment("Да", Some(0), 3.2, 3.4), true),
            (segment("Ага", Some(0), 20.0, 21.0), false),
            (segment("Ага", Some(0), 25.0, 26.0), false),
            (segment("Ага", Some(0), 30.0, 31.0), false),
        ];
        let kept = filter_whisper(items);
        assert_eq!(
            kept.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            vec!["Как дела?", "Да"]
        );
    }
    #[test]
    fn whisper_filter_preserves_repeated_mono_replies_and_signoff() {
        let items = vec![
            (segment("Да", None, 1.0, 1.3), false),
            (segment("Да", None, 5.0, 5.3), false),
            (segment("Да", None, 9.0, 9.3), false),
            (segment("Спасибо за внимание!", None, 10.0, 11.0), false),
        ];
        assert_eq!(filter_whisper(items).len(), 4);
    }
    #[test]
    fn stereo_echo_prefers_system_audio_and_keeps_distinct_speech() {
        let input = vec![
            segment("Обсудим итоги встречи", Some(0), 0.0, 2.0),
            segment("Обсудим итоги встречи", Some(1), 0.5, 2.5),
            segment("Хорошо", Some(0), 4.0, 5.0),
        ];
        let output = deduplicate(input);
        assert_eq!(output.len(), 2);
        assert_eq!(output[0].channel, Some(1));
        assert_eq!(output[1].text, "Хорошо");
    }
    #[test]
    fn diarization_assigns_dominant_turns_and_keeps_ambiguous_segments_unlabelled() {
        let mut segments = vec![
            segment("first", None, 0.5, 2.0),
            segment("second", None, 2.2, 4.0),
            segment("short", None, 4.1, 4.4),
            segment("mixed", None, 4.0, 6.0),
        ];
        let turns = vec![
            SpeakerTurn {
                start: 0.0,
                end: 2.1,
                speaker: 0,
            },
            SpeakerTurn {
                start: 2.2,
                end: 4.0,
                speaker: 1,
            },
            SpeakerTurn {
                start: 4.0,
                end: 5.0,
                speaker: 0,
            },
            SpeakerTurn {
                start: 5.0,
                end: 6.0,
                speaker: 1,
            },
        ];
        attribute_speakers(&mut segments, &turns, DiarizationMode::Mixed);
        assert_eq!(segments[0].speaker.as_deref(), Some("Участник 1"));
        assert_eq!(segments[1].speaker.as_deref(), Some("Участник 2"));
        assert_eq!(segments[2].speaker.as_deref(), Some("Участник 1"));
        assert_eq!(
            segments[3].speaker.as_deref(),
            Some("Говорящий не определён")
        );
    }
    #[test]
    fn stereo_call_keeps_microphone_label_and_attributes_remote_channel() {
        let mut segments = vec![
            segment("Я на связи", Some(0), 0.0, 1.0),
            segment("Слышно хорошо", Some(1), 1.1, 2.0),
        ];
        let turns = vec![SpeakerTurn {
            start: 0.9,
            end: 2.0,
            speaker: 0,
        }];
        attribute_speakers(&mut segments, &turns, DiarizationMode::CallStereo);
        assert_eq!(segments[0].speaker.as_deref(), Some("Микрофон"));
        assert_eq!(segments[1].speaker.as_deref(), Some("Собеседник 1"));
    }
    #[test]
    fn real_multipart_switches_models_and_keeps_offsets() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/transcriptions", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for i in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut data = Vec::new();
                let mut buffer = [0; 4096];
                loop {
                    let n = stream.read(&mut buffer).unwrap();
                    assert!(n > 0);
                    data.extend_from_slice(&buffer[..n]);
                    if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&data[..pos]);
                        let length: usize = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse().unwrap())
                            })
                            .unwrap();
                        if data.len() >= pos + 4 + length {
                            break;
                        }
                    }
                }
                requests.push(String::from_utf8(data).unwrap());
                let (status, body) = if i == 0 {
                    ("400 Bad Request", "{}")
                } else {
                    (
                        "200 OK",
                        r#"{"text":"hello","segments":[{"start":1.25,"end":2.5,"text":"hello"}]}"#,
                    )
                };
                write!(stream, "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", status, body.len(), body).unwrap();
            }
            requests
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let client = reqwest::Client::new();
            let mut model_state =
                CloudModelState::new(settings::WHISPER_MODELS[0], settings::WHISPER_MODELS[1]);
            let payload =
                cloud_with_fallback(&client, &url, "test-key", b"audio bytes", &mut model_state)
                    .await
                    .unwrap();
            let parsed = parse_segments(&payload, 900.0, Some(1));
            assert_eq!(parsed[0].0.start, 901.25);
            assert_eq!(parsed[0].0.end, 902.5);
            assert_eq!(parsed[0].0.channel, Some(1));
            assert!(model_state.fallback.is_some());
            assert_eq!(model_state.models, settings::WHISPER_MODELS);
            cloud_with_fallback(&client, &url, "test-key", b"audio bytes", &mut model_state)
                .await
                .unwrap();
            assert_eq!(model_state.models.len(), 2);
        });
        let requests = server.join().unwrap();
        assert!(requests
            .iter()
            .all(|request| request.contains("multipart/form-data")
                && request.contains("audio bytes")
                && request.contains("timestamp_granularities[]")
                && request.contains("verbose_json")));
        assert!(requests[0].contains(settings::WHISPER_MODELS[0]));
        assert!(requests[1].contains(settings::WHISPER_MODELS[1]));
        assert!(requests[2].contains(settings::WHISPER_MODELS[1]));
    }
}

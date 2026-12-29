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

// Dropping the async operation (cancellation or timeout) signals native workers.
struct StopNative(Arc<AtomicBool>);
impl Drop for StopNative {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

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
pub(super) struct AudioJobs {
    entries: Mutex<HashMap<String, AudioJob>>,
    cancellations: Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>,
}

pub(super) async fn cancel_job(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<StatusCode> {
    let mut pending = state
        .audio_jobs
        .cancellations
        .lock()
        .map_err(ApiError::internal)?;
    if let Some(send) = pending.remove(&id) {
        let _ = send.send(());
        Ok(StatusCode::ACCEPTED)
    } else {
        Err(ApiError(
            StatusCode::CONFLICT,
            "Сохранение уже началось.".into(),
        ))
    }
}

impl AudioJobs {
    fn prune(jobs: &mut HashMap<String, AudioJob>) {
        jobs.retain(|_, job| match job {
            AudioJob::Running(_) => true,
            AudioJob::Finished {
                fetched_at: Some(fetched),
                ..
            } => fetched.elapsed() < FETCHED_JOB_RETENTION,
            AudioJob::Finished { completed_at, .. } => {
                completed_at.elapsed() < UNFETCHED_JOB_RETENTION
            }
        });
    }

    fn start(&self) -> ApiResult<String> {
        let mut jobs = self.entries.lock().map_err(ApiError::internal)?;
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
                    AudioJob::Finished {
                        fetched_at,
                        completed_at,
                        ..
                    } => Some((
                        fetched_at.is_none(),
                        fetched_at.unwrap_or(*completed_at),
                        id.clone(),
                    )),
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
        if let Ok(mut jobs) = self.entries.lock() {
            if let Some(AudioJob::Running(progress)) = jobs.get_mut(id) {
                update(progress);
            }
        }
    }

    fn finish(&self, id: &str, result: AudioResult) {
        if let Ok(mut jobs) = self.entries.lock() {
            if let Some(job) = jobs.get_mut(id) {
                if let AudioJob::Running(progress) = job {
                    *job = AudioJob::Finished {
                        completed_at: Instant::now(),
                        fetched_at: None,
                        result,
                        progress: *progress,
                    };
                }
            }
        }
    }

    fn response(&self, id: &str) -> ApiResult<Response> {
        let result = {
            let mut jobs = self.entries.lock().map_err(ApiError::internal)?;
            Self::prune(&mut jobs);
            match jobs.get_mut(id) {
                Some(AudioJob::Running(progress)) => Ok((
                    StatusCode::ACCEPTED,
                    json!({"status":"processing","progress":progress}),
                )),
                Some(AudioJob::Finished {
                    result,
                    progress,
                    fetched_at,
                    ..
                }) => {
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
    let (send, recv) = tokio::sync::oneshot::channel();
    // Legacy synchronous callers use the same physical capacity, deadline and durable
    // checkpoint as polling clients. Disconnecting does not drop a pending report.
    let _accepted = tokio::spawn(start_job_inner(state, fields, upload, None, Some(send)))
        .await
        .map_err(ApiError::internal)??;
    let (status, body) = recv.await.map_err(ApiError::internal)??;
    Ok((status, Json(body)).into_response())
}

pub(super) async fn start_audio_job(
    State(state): State<AppState>,
    form: Multipart,
) -> ApiResult<impl IntoResponse> {
    let (fields, upload) = read_audio_upload(form).await?;
    queue_audio_job(state, fields, upload).await
}

pub(super) async fn start_recording_job(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
    Json(fields): Json<Fields>,
) -> ApiResult<impl IntoResponse> {
    let mut fields = fields;
    // Determine persistence from the actual source, never trust source_kind from JSON.
    if value(&fields, "source_kind", "") == "dictation" {
        let file = super::recording_file(&state, id).await?;
        return queue_audio_job(
            state,
            fields,
            Upload {
                name: "dictation.wav".into(),
                file: InputAudio::Temporary(file),
            },
        )
        .await;
    }
    fields.insert("source_kind".into(), "call_recording".into());
    let for_path = id.clone();
    let (path, local_context) = state
        .database(move |db| {
            let path = db.draft_audio_path(&for_path)?;
            if path.is_none() {
                db.mark_missing_draft_audio(&for_path)?;
            }
            Ok((path, db.draft_local_context(&for_path)?))
        })
        .await?;
    let path = path
        .ok_or_else(|| ApiError::not_found("Аудиозапись недоступна или её текст уже сохранён."))?;
    // Only the two local recording characteristics may be inherited. A previous
    // transcription mode, cloud action or consent can never be restored here.
    if let Some((layout, count)) = local_context {
        fields.entry("speaker_layout".into()).or_insert(layout);
        fields
            .entry("participant_count".into())
            .or_insert_with(|| count.to_string());
    }
    start_job(
        state,
        fields,
        Upload {
            name: "recording.wav".into(),
            file: InputAudio::Draft(path),
        },
        Some(id),
    )
    .await
}

type DraftAttempt = (String, String);
type Queued = (StatusCode, Json<Value>);

async fn queue_audio_job(state: AppState, fields: Fields, upload: Upload) -> ApiResult<Queued> {
    start_job(state, fields, upload, None).await
}

async fn start_job(
    state: AppState,
    fields: Fields,
    upload: Upload,
    draft: Option<String>,
) -> ApiResult<Queued> {
    // Losing the HTTP caller while SQLite is reserving a draft must not strand that reservation.
    tokio::spawn(start_job_inner(state, fields, upload, draft, None))
        .await
        .map_err(ApiError::internal)?
}
async fn start_job_inner(
    state: AppState,
    fields: Fields,
    upload: Upload,
    draft: Option<String>,
    completion: Option<tokio::sync::oneshot::Sender<AudioResult>>,
) -> ApiResult<Queued> {
    if let Some(model) = fields.get("analysis_model") {
        state.settings.config()?.model(Some(model))?;
    }
    if fields
        .get("transcription_model")
        .is_some_and(|s| !settings::WHISPER_MODELS.contains(&s.as_str()))
    {
        return Err(ApiError::bad_request("Неизвестная модель расшифровки."));
    }
    let jobs = state.audio_jobs.clone();
    let id = jobs.start()?;
    let draft = if let Some(draft_id) = draft {
        let owned = draft_id.clone();
        let intent = json!(&fields);
        match state
            .database(move |db| db.begin_draft_attempt(&owned, &intent))
            .await
        {
            Ok(Some(attempt)) => Some((draft_id, attempt)),
            other => {
                let error = match other {
                    Err(e) => e,
                    _ => ApiError(
                        StatusCode::CONFLICT,
                        "Запись уже обрабатывается или недоступна для повтора.".into(),
                    ),
                };
                jobs.finish(&id, Err(error.clone()));
                return Err(error);
            }
        }
    } else {
        None
    };
    let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
    let batch = draft.is_none() && fields.get("batch").is_some_and(|v| v == "true");
    if batch {
        jobs.cancellations
            .lock()
            .map_err(ApiError::internal)?
            .insert(id.clone(), cancel);
    }
    let worker_id = id.clone();
    tokio::spawn(async move {
        let stop = StopNative(Arc::new(AtomicBool::new(false)));
        let work = analyze_uploaded_audio(
            state.clone(),
            fields,
            upload,
            Some(worker_id.clone()),
            draft.clone(),
            stop.0.clone(),
        );
        let limit = AUDIO_JOB_TIMEOUT;
        #[cfg(test)]
        let limit = state.test_audio_timeout.unwrap_or(limit);
        let cancellable = async move {
            let _stop = stop;
            tokio::select! {
                Ok(()) = &mut cancelled, if batch => Err(ApiError(StatusCode::CONFLICT, "Обработка отменена.".into())),
                result = work => result,
            }
        };
        let res = bounded_job(cancellable, limit).await;
        if let Ok(mut pending) = jobs.cancellations.lock() {
            pending.remove(&worker_id);
        }
        if let Err(e) = &res {
            let code = if e.0 == StatusCode::GATEWAY_TIMEOUT {
                "timeout"
            } else {
                "transcription_failed"
            };
            let token = worker_id.clone();
            // Revoke writes before releasing the *logical* slot. Blocking inference holds its own permit.
            if state
                .database(move |db| {
                    if let Some((id, attempt)) = draft {
                        db.fail_draft_attempt(&id, &attempt, code)?;
                    }
                    db.fail_saved_report(&token, code)
                })
                .await
                .is_err()
            {
                log::warn!("Failed to persist a terminal audio-job state");
            }
        }
        if let Some(send) = completion {
            if !send.is_closed() {
                let _ = send.send(res.clone());
            }
        }
        jobs.finish(&worker_id, res);
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"job_id":id}))))
}

async fn bounded_job(
    work: impl std::future::Future<Output = AudioResult> + Send + 'static,
    limit: Duration,
) -> AudioResult {
    match tokio::spawn(tokio::time::timeout(limit, work)).await {
        Ok(Ok(response)) => response,
        Ok(Err(_)) => Err(ApiError(
            StatusCode::GATEWAY_TIMEOUT,
            "Истекло время обработки аудио. Откройте сохранённую запись в истории.".into(),
        )),
        Err(error) => Err(ApiError::internal(error)),
    }
}
#[cfg(test)]
async fn run_audio_job(
    jobs: &AudioJobs,
    id: &str,
    work: impl std::future::Future<Output = AudioResult> + Send + 'static,
    limit: Duration,
) {
    jobs.finish(id, bounded_job(work, limit).await)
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

async fn analyze_uploaded_audio(
    state: AppState,
    fields: Fields,
    upload: Upload,
    job_id: Option<String>,
    draft: Option<DraftAttempt>,
    stop: Arc<AtomicBool>,
) -> AudioResult {
    let update =
        |change: fn(&mut AudioProgress)| state.audio_jobs.update(job_id.as_deref(), change);
    let mode = value(&fields, "transcription_mode", "local");
    let layout = value(&fields, "speaker_layout", "mixed");
    if !["local", "cloud"].contains(&mode) {
        return Err(ApiError::bad_request("Invalid transcription mode"));
    }
    if !["mixed", "rm_left_employee_right"].contains(&layout) {
        return Err(ApiError::bad_request("Invalid speaker layout"));
    }
    let stereo = layout != "mixed";
    // Omission does not authorize an outbound text request.
    let only = !fields.contains_key("transcribe_only") || flag(&fields, "transcribe_only")?;
    let cleanup = flag(&fields, "cleanup_transcript")?;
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
        return Err(ApiError::bad_request(
            "Для облачной расшифровки подключите OpenRouter.",
        ));
    }
    if mode == "cloud" {
        if !flag(&fields, "confirm_cloud_audio")? {
            return Err(ApiError::bad_request(
                "Подтвердите отправку аудио на облачную расшифровку.",
            ));
        }
        let expected = config
            .cloud_audio_route()
            .ok_or_else(|| ApiError::bad_request("Облачное подключение не настроено."))?;
        let sent = fields
            .get("cloud_audio_route")
            .and_then(|v| serde_json::from_str::<settings::CloudAudioRoute>(v).ok());
        if sent.as_ref() != Some(&expected) {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Маршрут облачной расшифровки изменился или не подтверждён. Аудио не отправлено."
                    .into(),
            ));
        }
    }
    let confirmed = fields
        .get("confirmed_text_route")
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let token = job_id.clone().unwrap_or_else(|| Uuid::new_v4().to_string());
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
    let speaker_permit = if diarization_mode.is_some() {
        Some(
            state
                .native_speaker_slots
                .clone()
                .acquire_owned()
                .await
                .map_err(ApiError::internal)?,
        )
    } else {
        None
    };
    let diarization = diarization_mode.map(|mode| {
        let service = state.diarization.clone();
        let ffmpeg = state.ffmpeg.clone();
        let upload = upload.clone();
        let channel = mode.is_call_stereo().then_some(1);
        let stop = stop.clone();
        let jobs = state.audio_jobs.clone();
        let job_id = job_id.clone();
        let task = tokio::task::spawn_blocking(move || -> Result<(Diarization, f64), String> {
            let _permit = speaker_permit;
            jobs.update(job_id.as_deref(), |progress| {
                progress.speakers = Some(SpeakerProgress::Running)
            });
            let run = (|| {
                let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
                let wav = dir.path().join("diarization.wav");
                extract_wav_cancelable(&ffmpeg, upload.file.path(), &wav, channel, &stop)?;
                let started = Instant::now();
                let diarization = service.diarize_cancelable(&wav, &stop)?;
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
            stop.clone(),
        )
        .await
        {
            Ok(result) => result,
            Err((reason, models)) => {
                log::warn!("Cloud transcription failed; switching to local transcription");
                let mut local = local(&state, upload.clone(), stereo, &config.local_asr, &config.tinyasr_language, stop.clone()).await.map_err(|e| ApiError::invalid(format!("Облачная расшифровка не удалась: {reason} Локальная расшифровка тоже не удалась: {e}")))?;
                local.fallback = Some(reason);
                local.models = models;
                local.models.push(local.engine.clone());
                local.used_mode = "local_fallback";
                local
            }
        }
    } else {
        local(
            &state,
            upload.clone(),
            stereo,
            &config.local_asr,
            &config.tinyasr_language,
            stop.clone(),
        )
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
    if result.engine != super::tinyasr::ENGINE
        && crate::asr::gpu_device().is_some()
        && result.device == Some("cpu")
    {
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
    let (mut transcript, mut cues) =
        render_transcript(&result.segments, stereo, diarized, dictation, &mut warnings);
    // Near-miss words for review. Nothing is changed here: the user decides whether a
    // short abbreviation really is the dictionary term.
    let segments = result.segments.clone();
    let suggestions = tokio::task::spawn_blocking(move || {
        crate::glossary::suggest(
            segments.iter().map(|segment| segment.text.as_str()),
            &dictionary,
        )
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
    let capture_partial = if let Some((id, attempt)) = draft.clone() {
        state
            .database(move |db| db.draft_capture_partial(&id, &attempt))
            .await?
    } else {
        None
    };
    if capture_partial == Some(true) {
        warnings.push(
            "Запись созвона завершилась досрочно. Часть разговора могла не попасть в аудиофайл."
                .into(),
        );
    }
    let metadata = json!({
        "transcription_partial":result.partial, "capture_partial":capture_partial, "original_filename":upload.name, "transcription_requested_mode":mode,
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
        "gigaam_backend":if result.engine == super::tinyasr::ENGINE { None } else { result.device },
        "transcription_models_used":result.models.join(", ")
    });
    if dictation {
        // Dictation is an ephemeral tool; never persist its audio or transcript.
        return Ok((
            StatusCode::OK,
            json!({"status":"success","transcription":transcript,"segments":cues,"stats":stats,"suggestions":suggestions,"warnings":warnings,"metadata":metadata}),
        ));
    }
    // Cross the cancellation barrier before handing work to SQLite. Once
    // committed, a transcript belongs to the user and must never be discarded.
    if draft.is_none()
        && fields.get("batch").is_some_and(|v| v == "true")
        && state
            .audio_jobs
            .cancellations
            .lock()
            .map_err(ApiError::internal)?
            .remove(&token)
            .is_none()
    {
        return Err(ApiError(StatusCode::CONFLICT, "Обработка отменена.".into()));
    }
    let mut row = metadata.clone();
    row["folder_id"] = json!(fields.get("folder_id"));
    row["analysis_type"] = json!(value(&fields, "analysis_type", "Arbitrary"));
    row["length_mode"] = json!(value(&fields, "length_mode", "Medium"));
    row["analysis_result"] = json!("");
    row["source_kind"] = json!("audio");
    row["transcription"] = json!(&transcript);
    row["transcript_warnings"] = json!(&warnings);
    let work_draft = draft.clone();
    let db_token = token.clone();
    let raw_cues = cues.clone();
    let history_id = state
        .database(move |db| {
            db.checkpoint_transcript(
                &row,
                &raw_cues,
                work_draft
                    .as_ref()
                    .map(|(id, attempt)| (id.as_str(), attempt.as_str())),
                &db_token,
                !only,
            )
        })
        .await?
        .ok_or_else(|| {
            ApiError(
                StatusCode::CONFLICT,
                "Эта попытка уже завершена или запись удалена.".into(),
            )
        })?;
    let mut playback = false;
    // The durable checkpoint considers retention in its SQLite transaction.
    // Always attempt pending copies even if the global setting changes afterwards.
    let pending_copy = if let Some((id, _)) = &draft {
        let id = id.clone();
        state
            .database(move |db| db.pending_copy(&id))
            .await?
            .is_some()
    } else {
        false
    };
    if pending_copy || state.database(Store::retain_audio).await.unwrap_or(false) {
        let media = upload.clone();
        let ffmpeg = state.ffmpeg.clone();
        let store = state.store.clone();
        let pending_draft = if pending_copy {
            draft.as_ref().map(|(id, _)| id.clone())
        } else {
            None
        };
        playback = tokio::task::spawn_blocking(move || {
            let bytes = preview_mp3(&ffmpeg, media.file.path())?;
            if let Some(id) = pending_draft {
                if !store
                    .save_pending_playback(&id, history_id, bytes)
                    .map_err(|e| e.to_string())?
                {
                    return Err("Копия аудио уже обработана.".into());
                }
                Ok(())
            } else {
                store
                    .save_playback(history_id, bytes)
                    .map_err(|e| e.to_string())
            }
        })
        .await
        .is_ok_and(|r| r.is_ok());
        if !playback {
            warnings.push(if pending_copy {"Расшифровка сохранена. Исходный WAV сохранён в незавершённых записях: повторите создание аудиокопии."} else {"Расшифровка сохранена без копии аудио."}.into());
        }
    }
    if !result.partial && (!pending_copy || playback) {
        if let Some((id, _)) = draft {
            if state
                .database(move |db| db.cleanup_completed_draft(&id))
                .await
                .is_err()
            {
                warnings.push(
                    "Текст сохранён. Локальная копия аудио будет очищена при следующем запуске."
                        .into(),
                );
            }
        }
    }
    // Before optional model editing, the original is already committed and searchable.
    let mut raw_available = false;
    if value(&fields, "source_kind", "") != "dictation" && cleanup {
        let cleaned = async {
            let current = state.settings.config()?;
            let route = require_text_route(
                &current,
                &current.provider.cleanup_model,
                confirmed.as_ref(),
            )?;
            let corrected = correct_audio_segments(&current.provider, &result.segments)
                .await
                .map_err(ApiError::unavailable)?;
            for (s, text) in result.segments.iter_mut().zip(corrected) {
                s.text = text;
            }
            let (new_text, new_cues) =
                render_transcript(&result.segments, stereo, diarized, false, &mut Vec::new());
            let (text, cs, tok) = (new_text.clone(), new_cues.clone(), token.clone());
            let ok = state
                .database(move |db| {
                    db.save_corrected_checkpoint(history_id, &tok, &text, &cs, &json!(route))
                })
                .await?;
            if !ok {
                return Err(ApiError(StatusCode::CONFLICT, "Запись изменилась.".into()));
            }
            Ok::<_, ApiError>((new_text, new_cues))
        }
        .await;
        match cleaned {
            Ok((text, cs)) => {
                raw_available = true;
                transcript = text;
                cues = cs;
            }
            Err(error) => {
                if error.0 == StatusCode::CONFLICT && !only {
                    warnings.push("Подключение для правки текста изменилось.".into());
                }
                warnings
                    .push("Текст не исправлен. В истории сохранена исходная расшифровка.".into());
            }
        }
    }
    let mut body = json!({"status":"success","history_id":history_id,"report_status":"not_requested","transcription":transcript,"segments":cues,
        "stats":crate::stats::summary(&cues),"suggestions":suggestions,"warnings":warnings,"metadata":metadata});
    body["metadata"]["playback"] = json!(playback);
    body["metadata"]["raw_available"] = json!(i64::from(raw_available));
    body["metadata"]["revision"] = json!(0);
    if only {
        return Ok((StatusCode::OK, body));
    }
    update(|p| p.phase = AudioPhase::Reporting);
    let run = async {
        let current = state.settings.config()?;
        let report = ReportRequest::from_fields(&state, &fields, &current).await?;
        require_text_route(&current, &report.model, confirmed.as_ref())?;
        let text = state
            .database(move |db| db.get_analysis(history_id))
            .await?
            .and_then(|row| row["transcription"].as_str().map(str::to_owned))
            .ok_or_else(|| ApiError::not_found("Запись удалена."))?;
        let (execution, meta) = report
            .execute_indexed(&state, &current, history_id, &text)
            .await?;
        let (tok, content, data) = (token.clone(), execution.content.clone(), meta.clone());
        if !state
            .database(move |db| db.finish_saved_report(history_id, &tok, &content, &data))
            .await?
        {
            return Err(ApiError(StatusCode::CONFLICT, "Запись изменилась.".into()));
        }
        Ok::<_, ApiError>((execution, meta))
    }
    .await;
    match run {
        Ok((execution, meta)) => {
            body["metadata"]
                .as_object_mut()
                .unwrap()
                .extend(meta.as_object().unwrap().clone());
            body["warnings"]
                .as_array_mut()
                .unwrap()
                .extend(report_warnings(&execution).into_iter().map(Value::String));
            body["analysis"] = json!(execution.content);
            body["report_status"] = json!("ready");
            Ok((StatusCode::OK, body))
        }
        Err(error) => {
            let code = if matches!(error.0, StatusCode::CONFLICT | StatusCode::BAD_REQUEST) {
                "route_changed"
            } else {
                "provider_unavailable"
            };
            state
                .database(move |db| db.fail_saved_report(&token, code))
                .await?;
            body["status"] = json!("transcribed");
            body["report_status"] = json!("failed");
            body["report_error_code"] = json!(code);
            if error.0 == StatusCode::SERVICE_UNAVAILABLE
                && confirmed
                    .as_ref()
                    .is_some_and(|route| route["provider"] == "ollama")
            {
                body["report_error_message"] = json!(error.1);
            }
            body["detail"] = json!(if code == "route_changed" {
                "Проверьте выбранное подключение. Текст сохранён."
            } else {
                "Отчёт не сформирован. Текст сохранён."
            });
            Ok((StatusCode::SERVICE_UNAVAILABLE, body))
        }
    }
}

fn render_transcript(
    segments: &[Segment],
    stereo: bool,
    diarized: bool,
    dictation: bool,
    warnings: &mut Vec<String>,
) -> (String, Vec<crate::export::Cue>) {
    let cues: Vec<_> = if segments.len() <= crate::export::MAX_SEGMENTS {
        let cues: Vec<_> = segments
            .iter()
            .filter_map(crate::export::Cue::from_segment)
            .collect();
        if cues.len() < segments.len() {
            warnings.push("У некоторых фрагментов нет точных таймкодов. Они доступны в текстовой расшифровке.".into());
        }
        cues
    } else {
        warnings.push("Слишком много фрагментов для сохранения таймкодов.".into());
        Vec::new()
    };
    let lines = if stereo || diarized {
        let mut merged: Vec<Segment> = Vec::new();
        for segment in segments.iter().cloned() {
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
        merged
    } else {
        segments.to_vec()
    };
    let labelled = stereo || diarized;
    let transcript = lines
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
    (transcript, cues)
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
            .map(|(i, segment)| {
                format!(
                    "[{}] {}",
                    i + 1,
                    segment
                        .text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            })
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

// WebKit cannot decode every container accepted by FFmpeg. Convert on
// demand without writing to meeting history when retention is disabled.
pub(super) async fn retain_draft_audio(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<StatusCode> {
    let owned = id.clone();
    let (history, path) = state
        .database(move |db| Ok((db.pending_copy(&owned)?, db.draft_audio_path(&owned)?)))
        .await?;
    let (Some(history), Some(path)) = (history, path) else {
        return Err(ApiError::not_found("Запись не ожидает сохранения аудио."));
    };
    let ffmpeg = state.ffmpeg.clone();
    let permit = state
        .native_asr_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(ApiError::internal)?;
    let store = state.store.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let bytes = preview_mp3(&ffmpeg, &path).map_err(ApiError::invalid)?;
        if !store
            .save_pending_playback(&id, history, bytes)
            .map_err(ApiError::internal)?
        {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Копия аудио уже обработана.".into(),
            ));
        }
        store
            .cleanup_completed_draft(&id)
            .map_err(ApiError::internal)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
    .map_err(ApiError::internal)?
}

pub(super) async fn preview(State(state): State<AppState>, form: Multipart) -> ApiResult<Response> {
    let (_, upload) = read_audio_upload(form).await?;
    let permit = state
        .native_asr_slots
        .acquire_owned()
        .await
        .map_err(ApiError::internal)?;
    let bytes = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        preview_mp3(&state.ffmpeg, upload.file.path())
    })
    .await
    .map_err(ApiError::internal)?
    .map_err(ApiError::invalid)?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/mpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

fn preview_mp3(ffmpeg: &Path, input: &Path) -> Result<Vec<u8>, String> {
    let out = NamedTempFile::new().map_err(|e| e.to_string())?;
    let mut command = Command::new(ffmpeg);
    command
        .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(input)
        .args([
            "-map",
            "0:a:0",
            "-map_metadata",
            "-1",
            "-vn",
            "-ac",
            "1",
            "-ar",
            "24000",
            "-c:a",
            "libmp3lame",
            "-b:a",
            "48k",
            "-fs",
            "67108864",
            "-f",
            "mp3",
        ])
        .arg(out.path());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    if !run_command(
        &mut command,
        Duration::from_secs(600),
        "Не удалось сохранить аудио.",
    )?
    .success()
        || !out
            .as_file()
            .metadata()
            .is_ok_and(|m| (1..67108864).contains(&m.len()))
    {
        return Err("Не удалось сохранить аудио.".into());
    }
    std::fs::read(out.path()).map_err(|e| e.to_string())
}

pub(super) fn extract_wav_cancelable(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    channel: Option<usize>,
    stop: &AtomicBool,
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
    let status = crate::process::run_command_cancelable(
        &mut command,
        Duration::from_secs(1800),
        FAILURE,
        stop,
    )?;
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
    let latest_ends: Vec<_> = turns
        .iter()
        .scan(f64::NEG_INFINITY, |end, turn| {
            *end = end.max(turn.end);
            Some(*end)
        })
        .collect();
    for segment in segments {
        if mode == DiarizationMode::CallStereo && segment.channel == Some(0) {
            segment.speaker = Some("Микрофон".to_owned());
            continue;
        }
        let duration = (segment.end - segment.start).max(0.001);
        let mut overlaps: Vec<(usize, f64)> = Vec::new();
        let first = latest_ends.partition_point(|end| *end <= segment.start);
        for turn in turns[first..]
            .iter()
            .take_while(|turn| turn.start < segment.end)
        {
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
    model: &str,
    language: &str,
    stop: Arc<AtomicBool>,
) -> Result<Transcript, String> {
    let asr = state.asr.clone();
    let tinyasr = state.tinyasr.clone();
    let ffmpeg = state.ffmpeg.clone();
    let language = language.to_owned();
    let use_tinyasr = model == "tinyasr";
    let engine = if use_tinyasr {
        super::tinyasr::ENGINE
    } else {
        asr.engine()
    }
    .to_string();
    #[cfg(test)]
    let mocked = state.test_transcriber.clone();
    let permit = state
        .native_asr_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| e.to_string())?;
    let transcription = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        #[cfg(test)]
        if let Some(mock) = mocked {
            return mock(upload.file.path(), &stop);
        }
        if use_tinyasr {
            tinyasr.transcribe(&ffmpeg, upload.file.path(), stereo, &language, &stop)
        } else {
            asr.transcribe_cancelable(upload.file.path(), stereo, stop)
        }
    })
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
    stop: Arc<AtomicBool>,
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
    let permit = state
        .native_asr_slots
        .clone()
        .acquire_owned()
        .await
        .map_err(|e| (e.to_string(), vec![]))?;
    let lists = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        (0..channels)
            .map(|channel| -> Result<Chunks, String> {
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
                run_ffmpeg(&mut cmd, &stop)?;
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
            })
            .collect::<Vec<_>>()
    })
    .await
    .map_err(|error| (error.to_string(), vec![]))?;
    let requested_models = vec![model.to_owned()];
    let mut segments: Vec<(Segment, bool)> = Vec::new();
    let mut cost = 0.0;
    let mut channel_error = None;
    for (channel, list) in lists.into_iter().enumerate() {
        let result = async {
            for (path, offset) in list? {
                let bytes = tokio::fs::read(path)
                    .await
                    .map_err(|error| error.to_string())?;
                let payload =
                    cloud_chunk(&state.client, TRANSCRIPTIONS_URL, key, model, &bytes).await?;
                cost += payload["usage"]["cost"].as_f64().unwrap_or(0.0);
                segments.extend(parse_segments(&payload, offset, stereo.then_some(channel)));
            }
            Ok::<_, String>(())
        }
        .await;
        if let Err(error) = result {
            log::warn!("Cloud transcription channel {channel} was incomplete: {error}");
            channel_error = Some(error);
        }
    }
    let segments = filter_whisper(segments);
    let partial = channel_error.is_some();
    if segments.is_empty() {
        if let Some(error) = channel_error {
            return Err((error, requested_models));
        }
    }
    Ok(Transcript {
        segments,
        engine: model.to_owned(),
        used_mode: "cloud",
        models: requested_models,
        fallback: None,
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

fn run_ffmpeg(command: &mut Command, stop: &AtomicBool) -> Result<(), String> {
    const FAILURE: &str = "Не удалось подготовить аудио для облачной расшифровки.";
    let status =
        crate::process::run_command_cancelable(command, Duration::from_secs(600), FAILURE, stop)?;
    if status.success() {
        Ok(())
    } else {
        Err(FAILURE.into())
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
        tokio::time::sleep_until(
            deadline.min(tokio::time::Instant::now() + Duration::from_secs_f64(delay)),
        )
        .await;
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
        jobs.update(Some(&id), |progress| {
            progress.phase = AudioPhase::Transcribing
        });
        jobs.update(Some(&id), |progress| {
            progress.speakers = Some(SpeakerProgress::Done)
        });
        assert!(matches!(
            jobs.entries.lock().unwrap().get(&id),
            Some(AudioJob::Running(AudioProgress {
                phase: AudioPhase::Transcribing,
                speakers: Some(SpeakerProgress::Done),
            })),
        ));
        jobs.update(Some(&id), |progress| progress.phase = AudioPhase::Reporting);
        jobs.finish(&id, Ok((StatusCode::OK, json!({"status":"success"}))));
        assert!(matches!(
            jobs.entries.lock().unwrap().get(&id),
            Some(AudioJob::Finished {
                progress: AudioProgress {
                    phase: AudioPhase::Reporting,
                    speakers: Some(SpeakerProgress::Done),
                },
                ..
            }),
        ));
    }
    #[test]
    fn stalled_job_releases_capacity_and_returns_a_terminal_error() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                let jobs = AudioJobs::default();
                let id = jobs.start().unwrap();
                let other = jobs.start().unwrap();
                assert!(jobs.start().is_err());
                run_audio_job(&jobs, &id, std::future::pending(), Duration::from_millis(1)).await;
                let next = jobs.start().unwrap();
                assert_ne!(id, next);
                jobs.finish(&id, Ok((StatusCode::OK, json!({"text":"late"}))));
                assert_eq!(
                    jobs.response(&id).unwrap().status(),
                    StatusCode::GATEWAY_TIMEOUT
                );
                assert_eq!(
                    jobs.response(&other).unwrap().status(),
                    StatusCode::ACCEPTED
                );
                assert_eq!(jobs.response(&next).unwrap().status(), StatusCode::ACCEPTED);
                jobs.finish(&next, Ok((StatusCode::OK, json!({"text":"fresh"}))));
                assert_eq!(jobs.response(&next).unwrap().status(), StatusCode::OK);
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
        let cache = jobs.entries.lock().unwrap();
        assert_eq!(cache.len(), 8);
        assert!(cache.contains_key(&running));
        assert!(!cache.contains_key(&finished[3]));
        drop(cache);
        jobs.finish(&running, Ok((StatusCode::OK, json!({}))));
        jobs.start().unwrap();
        assert!(!jobs.entries.lock().unwrap().contains_key(&finished[0]));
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
    fn real_multipart_keeps_the_selected_model_and_offsets() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/transcriptions", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for i in 0..2 {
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
            let selected = settings::WHISPER_MODELS[0];
            let failed = cloud_chunk(&client, &url, "test-key", selected, b"audio bytes").await;
            assert!(
                failed.is_err(),
                "a rejected model request must surface the error"
            );
            // Simulate a later explicit retry: only the selected model receives either request.
            let payload = cloud_chunk(&client, &url, "test-key", selected, b"audio bytes")
                .await
                .unwrap();
            let parsed = parse_segments(&payload, 900.0, Some(1));
            assert_eq!(parsed[0].0.start, 901.25);
            assert_eq!(parsed[0].0.end, 902.5);
            assert_eq!(parsed[0].0.channel, Some(1));
        });
        let requests = server.join().unwrap();
        assert!(requests
            .iter()
            .all(|request| request.contains("multipart/form-data")
                && request.contains("audio bytes")
                && request.contains("timestamp_granularities[]")
                && request.contains("verbose_json")));
        assert_eq!(requests.len(), 2);
        assert!(requests
            .iter()
            .all(|request| request.contains(settings::WHISPER_MODELS[0])));
    }
}

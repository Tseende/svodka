mod library;
mod media;
mod records;
mod settings;
mod tinyasr;

use crate::{
    asr::AsrService, diarization::DiarizationService, glossary::Glossary, providers, store::Store,
};
use axum::extract::{DefaultBodyLimit, Multipart, Path as RoutePath, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;
use tower_http::cors::CorsLayer;

const MAX_UPLOAD: usize = 1024 * 1024 * 1024;
const MAX_FIELD: usize = 16 * 1024 * 1024;
type ApiResult<T> = Result<T, ApiError>;
type Fields = HashMap<String, String>;

#[derive(Clone, Debug)]
struct ApiError(StatusCode, String);

const CONFIRM_ROUTE:&str="Подключение не подтверждено или изменилось. Проверьте получателя и подтвердите отправку ещё раз.";
impl ApiError {
    fn route_confirmation() -> Self {
        Self(StatusCode::CONFLICT, CONFIRM_ROUTE.into())
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        log::error!("Backend operation failed: {error}");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Внутренняя ошибка svodka.".into(),
        )
    }

    fn bad_request(message: impl Into<String>) -> Self {
        Self(StatusCode::BAD_REQUEST, message.into())
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self(StatusCode::UNPROCESSABLE_ENTITY, message.into())
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self(StatusCode::NOT_FOUND, message.into())
    }

    fn unavailable(message: String) -> Self {
        Self(StatusCode::SERVICE_UNAVAILABLE, message)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = if self.0 == StatusCode::CONFLICT && self.1 == CONFIRM_ROUTE {
            json!({"code":"text_route_confirmation_required","detail":self.1})
        } else {
            json!({"detail":self.1})
        };
        (self.0, Json(body)).into_response()
    }
}

#[cfg(test)]
type TestTranscriber =
    dyn Fn(&Path, &AtomicBool) -> Result<crate::asr::Transcription, String> + Send + Sync;
#[cfg(test)]
type TestReport = dyn Fn(&str, &providers::TextRoute) -> Result<String, String> + Send + Sync;

#[derive(Clone)]
struct AppState {
    store: Arc<Store>,
    settings: Arc<settings::Settings>,
    glossary: Arc<Glossary>,
    asr: Arc<AsrService>,
    tinyasr: Arc<tinyasr::TinyAsr>,
    diarization: Arc<DiarizationService>,
    preparing: Arc<AtomicBool>,
    preparing_diarization: Arc<AtomicBool>,
    audio_jobs: Arc<media::AudioJobs>,
    native_asr_slots: Arc<tokio::sync::Semaphore>,
    #[cfg(test)]
    test_audio_timeout: Option<std::time::Duration>,
    #[cfg(test)]
    test_transcriber: Option<Arc<TestTranscriber>>,
    #[cfg(test)]
    test_report: Option<Arc<TestReport>>,
    native_speaker_slots: Arc<tokio::sync::Semaphore>,
    ffmpeg: PathBuf,
    client: reqwest::Client,
    token: Arc<str>,
    audio: crate::audio::AudioState,
}

impl AppState {
    async fn database<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store) -> rusqlite::Result<T> + Send + 'static,
    ) -> ApiResult<T> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || work(&store))
            .await
            .map_err(ApiError::internal)?
            .map_err(ApiError::internal)
    }
}

pub(crate) fn router(
    data: &Path,
    ffmpeg: PathBuf,
    ort_path: Option<PathBuf>,
    nemo_speech: PathBuf,
    token: &str,
    audio: crate::audio::AudioState,
) -> Result<Router, String> {
    let mut state = app_state(data, ffmpeg, ort_path, nemo_speech, token)?;
    audio.set_draft_store(state.store.clone())?;
    state.audio = audio;
    Ok(app_router(state))
}

fn app_state(
    data: &Path,
    ffmpeg: PathBuf,
    ort_path: Option<PathBuf>,
    nemo_speech: PathBuf,
    token: &str,
) -> Result<AppState, String> {
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let store = Store::new(data.join("analysis_history.db"));
    store.init().map_err(|e| e.to_string())?;
    store
        .recover_recording_drafts()
        .map_err(|e| e.to_string())?;
    store.recover_reports().map_err(|e| e.to_string())?;
    Ok(AppState {
        store: Arc::new(store),
        settings: Arc::new(settings::Settings::open(data).map_err(|e| e.1)?),
        glossary: Arc::new(Glossary::new(data.join("glossary.json"))),
        asr: Arc::new(AsrService::new(
            data.to_path_buf(),
            ffmpeg.clone(),
            ort_path,
        )),
        tinyasr: Arc::new(tinyasr::TinyAsr::new(data)),
        diarization: Arc::new(DiarizationService::new(data.to_path_buf(), nemo_speech)),
        preparing: Arc::new(AtomicBool::new(false)),
        preparing_diarization: Arc::new(AtomicBool::new(false)),
        audio_jobs: Arc::default(),
        #[cfg(test)]
        test_audio_timeout: None,
        #[cfg(test)]
        test_transcriber: None,
        #[cfg(test)]
        test_report: None,
        native_asr_slots: Arc::new(tokio::sync::Semaphore::new(1)),
        native_speaker_slots: Arc::new(tokio::sync::Semaphore::new(1)),
        ffmpeg,
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(150))
            .build()
            .map_err(|e| e.to_string())?,
        token: format!("Bearer {token}").into(),
        audio: Default::default(),
    })
}

fn app_router(state: AppState) -> Router {
    let origins = [
        HeaderValue::from_static("tauri://localhost"),
        HeaderValue::from_static("http://tauri.localhost"),
        HeaderValue::from_static("https://tauri.localhost"),
        HeaderValue::from_static("http://localhost:3000"),
    ];
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE]);
    Router::new()
        .route("/api/health", get(health))
        .route("/api/recording-drafts",get(list_drafts).delete(clear_drafts))
        .route("/api/recording-drafts/{id}",axum::routing::delete(delete_draft))
        .route("/api/recording-drafts/{id}/retain",post(media::retain_draft_audio))
        .route("/api/recording/{id}", get(recording))
        .route("/api/recording/{id}/jobs", post(media::start_recording_job).layer(DefaultBodyLimit::max(MAX_FIELD)))
        .route("/api/types", get(report_types))
        .route("/api/lengths", get(|| async { Json(json!({"lengths":{"Bullet":"Буллиты","Short":"Коротко","Medium":"Средне","Long":"Подробно"}})) }))
        .route("/api/ollama/models", post(ollama_models))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/analyze_text", post(analyze_text).layer(DefaultBodyLimit::max(MAX_FIELD)))
        .route("/api/preview", post(media::preview).layer(DefaultBodyLimit::max(MAX_UPLOAD + MAX_FIELD)))
        .route("/api/analyze_audio", post(media::analyze_audio).layer(DefaultBodyLimit::max(MAX_UPLOAD + MAX_FIELD)))
        .route("/api/analyze_audio/jobs", post(media::start_audio_job).layer(DefaultBodyLimit::max(MAX_UPLOAD + MAX_FIELD)))
        .route("/api/analyze_audio/jobs/{id}", get(media::audio_job_status).delete(media::cancel_job))
        .route("/api/transcription/gigaam/prepare", post(prepare_asr))
        .route("/api/transcription/gigaam/status", get(asr_status))
        .route("/api/transcription/tinyasr/prepare", post(tinyasr::prepare))
        .route("/api/transcription/tinyasr/status", get(tinyasr::status))
        .route(
            "/api/transcription/diarization/prepare",
            post(prepare_diarization),
        )
        .route(
            "/api/transcription/diarization/status",
            get(diarization_status),
        )
        .merge(records::routes())
        .merge(library::routes())
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .layer(cors)
        .with_state(state)
}

async fn list_drafts(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(
        json!({"recovery_failed":state.audio.recovery_failed(),"drafts":state.database(|db|db.list_recording_drafts()).await?}),
    ))
}
async fn delete_draft(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<StatusCode> {
    match state
        .database(move |db| db.delete_recording_draft(&id))
        .await?
    {
        None => {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Расшифровка ещё выполняется.".into(),
            ))
        }
        Some(false) => return Err(ApiError::not_found("Черновик не найден.")),
        Some(true) => (),
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn clear_drafts(State(state): State<AppState>) -> ApiResult<StatusCode> {
    if !state.database(|db| db.clear_recording_drafts()).await? {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Дождитесь завершения активной расшифровки.".into(),
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn recording_file(state: &AppState, id: String) -> ApiResult<Arc<NamedTempFile>> {
    let audio = state.audio.clone();
    tokio::task::spawn_blocking(move || crate::audio::finished_recording(&audio, &id))
        .await
        .map_err(ApiError::internal)?
        .map_err(ApiError::internal)?
        .ok_or_else(|| ApiError::not_found("Запись недоступна на диске."))
}

async fn recording(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<String>,
) -> ApiResult<Response> {
    let owned = id.clone();
    let file = if let Some(path) = state
        .database(move |db| db.draft_audio_path(&owned))
        .await?
    {
        tokio::fs::File::open(path)
            .await
            .map_err(|_| ApiError::not_found("Запись недоступна на диске."))?
    } else {
        let recording = recording_file(&state, id).await?;
        tokio::fs::File::from_std(recording.reopen().map_err(ApiError::internal)?)
    };
    let length = file.metadata().await.map_err(ApiError::internal)?.len();
    let body =
        axum::body::Body::from_stream(tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024));
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("audio/wav")),
            (header::CONTENT_LENGTH, HeaderValue::from(length)),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        ],
        body,
    )
        .into_response())
}

async fn authenticate(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        != Some(&state.token)
    {
        return ApiError(StatusCode::UNAUTHORIZED, "Unauthorized".into()).into_response();
    }
    next.run(request).await
}

async fn health(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let c = state.settings.config()?;
    let openrouter = !c.provider.openrouter_api_key.is_empty();
    Ok(Json(json!({
        "service":"openspeek","status":"healthy",
        "deepseek_configured":!c.provider.deepseek_api_key.is_empty(),
        "openrouter_configured":openrouter,"cloud_transcription_available":openrouter,
        "cloud_transcription_model":c.transcription_model
    })))
}

async fn report_types(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let templates = state.database(|db| db.list_templates()).await?;
    let mut types = serde_json::Map::new();
    for template in templates {
        let key = match template["id"].as_i64() {
            Some(-2) => "Arbitrary".into(),
            Some(-1) => "OneOnOne".into(),
            Some(id) => format!("Custom-{id}"),
            None => continue,
        };
        types.insert(key, template["name"].clone());
    }
    Ok(Json(json!({"types":types})))
}

async fn ollama_models(Json(body): Json<Value>) -> ApiResult<Json<Value>> {
    let url = providers::ollama::base_url(body["url"].as_str().unwrap_or_default())
        .map_err(ApiError::invalid)?;
    let models = providers::ollama::models(&url).await.map_err(ApiError::unavailable)?;
    Ok(Json(json!({"models":models})))
}

async fn get_settings(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    state.settings.snapshot().map(Json)
}

async fn put_settings(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    state.settings.update(&body).map(Json)
}

async fn prepare_asr(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    if state.asr.status()["state"] == "ready" {
        start_diarization_preparation(&state);
    } else if !state.preparing.swap(true, Ordering::AcqRel) {
        tokio::task::spawn_blocking(move || {
            match state.asr.prepare() {
                Ok(()) => start_diarization_preparation(&state),
                Err(error) => log::warn!("GigaAM asset preparation failed: {error}"),
            }
            state.preparing.store(false, Ordering::Release);
        });
    }
    (StatusCode::ACCEPTED, Json(json!({"status":"accepted"})))
}

async fn asr_status(State(state): State<AppState>) -> Json<Value> {
    let status = state.asr.status();
    if state.preparing.load(Ordering::Acquire)
        && matches!(status["state"].as_str(), Some("idle" | "error"))
    {
        return Json(json!({"state":"checking"}));
    }
    Json(status)
}

fn start_diarization_preparation(state: &AppState) {
    if state.diarization.status()["state"] != "ready"
        && !state.preparing_diarization.swap(true, Ordering::AcqRel)
    {
        let service = state.diarization.clone();
        let preparing = state.preparing_diarization.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(error) = service.prepare() {
                log::warn!("Diarization preparation failed: {error}");
            }
            preparing.store(false, Ordering::Release);
        });
    }
}

async fn prepare_diarization(State(state): State<AppState>) -> (StatusCode, Json<Value>) {
    start_diarization_preparation(&state);
    (StatusCode::ACCEPTED, Json(json!({"status":"accepted"})))
}

async fn diarization_status(State(state): State<AppState>) -> Json<Value> {
    let status = state.diarization.status();
    if state.preparing_diarization.load(Ordering::Acquire)
        && matches!(status["state"].as_str(), Some("idle" | "error"))
    {
        return Json(json!({"state":"checking"}));
    }
    Json(status)
}

struct Upload {
    name: String,
    file: InputAudio,
}
enum InputAudio {
    Temporary(Arc<NamedTempFile>),
    Draft(PathBuf),
}
impl InputAudio {
    fn path(&self) -> &Path {
        match self {
            Self::Temporary(t) => t.path(),
            Self::Draft(p) => p,
        }
    }
}

async fn read_form(form: Multipart, file_limit: usize) -> ApiResult<(Fields, Option<Upload>)> {
    read_form_with_limit(form, file_limit, MAX_FIELD).await
}

async fn read_form_with_limit(
    mut form: Multipart,
    file_limit: usize,
    field_limit: usize,
) -> ApiResult<(Fields, Option<Upload>)> {
    let mut fields = Fields::new();
    let mut upload = None;
    let mut field_bytes = 0;
    while let Some(mut field) = form.next_field().await.map_err(form_error)? {
        let name = field.name().unwrap_or_default().to_owned();
        if name == "file" && field.file_name().is_some() && file_limit > 0 {
            if upload.is_some() {
                return Err(ApiError::bad_request("Ожидается один файл."));
            }
            let name = sanitise_filename(field.file_name().unwrap_or_default());
            let file = NamedTempFile::new().map_err(ApiError::internal)?;
            let mut writer = tokio::fs::File::from_std(file.reopen().map_err(ApiError::internal)?);
            let mut size = 0;
            while let Some(chunk) = field.chunk().await.map_err(form_error)? {
                size += chunk.len();
                if size > file_limit {
                    return Err(ApiError(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Файл слишком большой.".into(),
                    ));
                }
                writer.write_all(&chunk).await.map_err(ApiError::internal)?;
            }
            writer.flush().await.map_err(ApiError::internal)?;
            upload = Some(Upload {
                name,
                file: InputAudio::Temporary(Arc::new(file)),
            });
        } else {
            let mut data = Vec::new();
            while let Some(chunk) = field.chunk().await.map_err(form_error)? {
                field_bytes += chunk.len();
                if field_bytes > field_limit {
                    return Err(ApiError(
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "Данные формы слишком велики.".into(),
                    ));
                }
                data.extend_from_slice(&chunk);
            }
            fields.insert(
                name,
                String::from_utf8(data)
                    .map_err(|_| ApiError::bad_request("Invalid form encoding"))?,
            );
        }
    }
    Ok((fields, upload))
}

fn sanitise_filename(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn form_error(error: axum::extract::multipart::MultipartError) -> ApiError {
    ApiError(error.status(), error.body_text())
}

fn value<'a>(fields: &'a Fields, key: &str, default: &'a str) -> &'a str {
    fields.get(key).map(String::as_str).unwrap_or(default)
}

fn flag(fields: &Fields, key: &str) -> ApiResult<bool> {
    match value(fields, key, "false").to_ascii_lowercase().as_str() {
        "true" | "1" | "t" | "on" | "y" | "yes" => Ok(true),
        "false" | "0" | "f" | "off" | "n" | "no" => Ok(false),
        _ => Err(ApiError::invalid(format!("Invalid boolean: {key}"))),
    }
}

fn require_text_route(
    config: &settings::Config,
    model: &str,
    confirmed: Option<&Value>,
) -> ApiResult<providers::TextRoute> {
    if confirmed.is_none() {
        return Err(ApiError::route_confirmation());
    }
    let route = providers::resolve_route(&config.provider, model).map_err(ApiError::bad_request)?;
    if confirmed != Some(&json!(&route)) {
        return Err(ApiError::route_confirmation());
    }
    Ok(route)
}

struct ReportRequest {
    number_transcript_lines: bool,
    analysis_type: String,
    label: Option<String>,
    prompt: Option<String>,
    length: String,
    model: String,
}

impl ReportRequest {
    async fn from_fields(
        state: &AppState,
        fields: &Fields,
        config: &settings::Config,
    ) -> ApiResult<Self> {
        let analysis_type = value(fields, "analysis_type", "Arbitrary").to_owned();
        let template = match analysis_type.as_str() {
            "Arbitrary" | "OneOnOne" => {
                let id = if analysis_type == "Arbitrary" { -2 } else { -1 };
                state
                    .database(move |db| db.get_template(id))
                    .await?
                    .ok_or_else(|| ApiError::not_found("Шаблон отчёта удалён."))?
            }
            name if name.starts_with("Custom-") => {
                let id = name[7..]
                    .parse()
                    .map_err(|_| ApiError::not_found("Шаблон отчёта не найден."))?;
                state
                    .database(move |db| db.get_template(id))
                    .await?
                    .ok_or_else(|| ApiError::not_found("Шаблон отчёта не найден."))?
            }
            _ => return Err(ApiError::bad_request("Invalid analysis type")),
        };
        let allowed = ["Bullet", "Short", "Medium", "Long", "Standard"];
        let length = [
            value(fields, "length_mode", "Medium"),
            value(fields, "length", "Standard"),
        ]
        .into_iter()
        .find(|mode| allowed.contains(mode))
        .filter(|mode| *mode != "Standard")
        .unwrap_or("Medium");
        let model = config.model(fields.get("analysis_model").map(String::as_str))?;
        if model != config.analysis_model {
            return Err(ApiError::route_confirmation());
        }
        Ok(Self {
            number_transcript_lines: template["id"]
                .as_i64()
                .is_some_and(crate::store::is_v4_template),
            analysis_type,
            length: length.into(),
            label: template["name"].as_str().map(str::to_owned),
            prompt: template["prompt"].as_str().map(str::to_owned),
            model,
        })
    }

    async fn execute(
        &self,
        config: &settings::Config,
        text: &str,
    ) -> ApiResult<providers::AnalysisExecution> {
        let numbered;
        let text = if self.number_transcript_lines {
            numbered = text
                .lines()
                .enumerate()
                .map(|(index, line)| format!("[{}] {line}", index + 1))
                .collect::<Vec<_>>()
                .join("\n");
            numbered.as_str()
        } else {
            text
        };
        providers::report(
            &config.provider,
            text,
            &self.analysis_type,
            &self.length,
            &self.model,
            self.prompt.as_deref(),
        )
        .await
        .map_err(ApiError::unavailable)
    }

    async fn execute_indexed(
        mut self,
        state: &AppState,
        config: &settings::Config,
        id: i64,
        text: &str,
    ) -> ApiResult<(providers::AnalysisExecution, Value)> {
        let cues = state.database(move |db| db.get_segments(id)).await?;
        let source = crate::store::library::report_source(text, &cues);
        if source.is_some() {
            self.number_transcript_lines = true;
            self.prompt.get_or_insert_with(String::new).push_str("\nПосле каждого решения и поручения укажи точный номер подтверждающей реплики в формате [12]. При нескольких источниках пиши [12] [15]. Не придумывай номера, сроки или ответственных.");
        }
        let execution = self
            .execute_saved(state, config, source.as_deref().unwrap_or(text))
            .await?;
        let mut meta = self.metadata(&execution);
        meta["indexed_report"] = json!(source.is_some());
        meta["source_count"] = json!(cues.len());
        Ok((execution, meta))
    }
    async fn execute_saved(
        &self,
        _state: &AppState,
        config: &settings::Config,
        text: &str,
    ) -> ApiResult<providers::AnalysisExecution> {
        #[cfg(test)]
        if let Some(mock) = &_state.test_report {
            let route = providers::resolve_route(&config.provider, &self.model)
                .map_err(ApiError::bad_request)?;
            let content = mock(text, &route).map_err(ApiError::unavailable)?;
            return Ok(providers::AnalysisExecution {
                route,
                requested_model: self.model.clone(),
                used_model: self.model.clone(),
                report_word_count: content.split_whitespace().count(),
                content,
                fallback_reason: None,
                report_was_compressed: false,
                report_was_truncated: false,
                warnings: vec![],
            });
        }
        self.execute(config, text).await
    }
    fn metadata(&self, execution: &providers::AnalysisExecution) -> Value {
        json!({
            "text_route":execution.route,
            "analysis_type": self.analysis_type,
            "analysis_type_label": self.label,
            "length": self.length,
            "analysis_model_requested": execution.requested_model,
            "analysis_model_used": execution.used_model,
            "analysis_model_fallback_reason": execution.fallback_reason,
            "report_word_count": execution.report_word_count,
            "report_was_compressed": execution.report_was_compressed,
            "report_was_truncated": execution.report_was_truncated
        })
    }
}

fn report_warnings(execution: &providers::AnalysisExecution) -> Vec<String> {
    let mut warnings = execution.warnings.clone();
    if execution.report_was_truncated {
        warnings.push("Модель оборвала отчет по лимиту токенов. Текст может быть неполным — повторите анализ.".into());
    }
    warnings
}

async fn analyze_text(State(state): State<AppState>, form: Multipart) -> ApiResult<Json<Value>> {
    let (fields, _) = read_form(form, 0).await?;
    let text = fields
        .get("text")
        .ok_or_else(|| ApiError::invalid("Text is required"))?;
    if text.trim().is_empty() {
        return Err(ApiError::bad_request("Text cannot be empty"));
    }
    let config = state.settings.config()?;
    let request = ReportRequest::from_fields(&state, &fields, &config).await?;
    let confirmed = fields
        .get("confirmed_text_route")
        .and_then(|r| serde_json::from_str(r).ok());
    require_text_route(&config, &request.model, confirmed.as_ref())?;
    let result = request.execute(&config, text).await?;
    Ok(Json(json!({
        "status":"success","analysis":result.content,"source_text":text,
        "warnings":report_warnings(&result),"metadata":request.metadata(&result)
    })))
}

#[cfg(test)]
mod tests;

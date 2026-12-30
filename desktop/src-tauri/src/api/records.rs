use super::{flag, read_form, read_form_with_limit, ApiError, ApiResult, AppState, MAX_FIELD};
use crate::export::{self, Cue, MAX_SEGMENTS};
use crate::providers::{self, ChatError, ChatMessage, VARIANT_PROMPT_VERSION};
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Map, Value};

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/api/save_analysis",
            post(save).layer(DefaultBodyLimit::max(2 * MAX_FIELD + 64 * 1024)),
        )
        .route("/api/history", get(history))
        .route("/api/history/search", get(transcript_search))
        .route(
            "/api/history/{id}",
            get(detail).patch(rename).delete(delete),
        )
        .route(
            "/api/history/{id}/report",
            post(retry_report).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route("/api/history/{id}/stats", get(conversation_stats))
        .route("/api/history/{id}/segments", get(history_segments))
        .route(
            "/api/report-templates",
            get(templates).post(create_template),
        )
        .route(
            "/api/report-templates/{id}",
            axum::routing::put(update_template).delete(delete_template),
        )
        .route("/api/analyses/{id}/variants", post(variant))
        .route("/api/analyses/{id}/chat", get(chat_history).post(chat))
        .route(
            "/api/glossary",
            get(glossary)
                .put(save_glossary)
                .layer(DefaultBodyLimit::max(MAX_FIELD)),
        )
}

/// The user's dictionary: names and terms, with the wrong forms to replace.
async fn glossary(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let entries = state.glossary.read().map_err(ApiError::internal)?;
    Ok(Json(json!({"status":"success","entries":entries})))
}

async fn save_glossary(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let entries: Vec<crate::glossary::Entry> =
        serde_json::from_value(body.get("entries").cloned().unwrap_or(Value::Null))
            .map_err(|_| ApiError::invalid("Проверьте формат словаря."))?;
    crate::glossary::validate(&entries).map_err(ApiError::invalid)?;
    let saved = state.glossary.save(&entries).map_err(ApiError::internal)?;
    Ok(Json(json!({"status":"success","entries":saved})))
}

async fn save(State(state): State<AppState>, form: Multipart) -> ApiResult<Json<Value>> {
    let (mut fields, _) = read_form_with_limit(form, 0, 2 * MAX_FIELD).await?;
    let encoded = fields.remove("segments");
    let transcript_id = fields
        .remove("transcript_id")
        .map(|value| {
            value
                .parse::<i64>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or_else(|| ApiError::invalid("Некорректный ID расшифровки."))
        })
        .transpose()?;
    if fields.values().map(String::len).sum::<usize>() > MAX_FIELD {
        return Err(ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Данные формы слишком велики.".into(),
        ));
    }
    if transcript_id.is_some() && encoded.is_some() {
        return Err(ApiError::invalid(
            "При добавлении отчёта используются сохранённые таймкоды.",
        ));
    }
    let segments = encoded.as_deref().and_then(|encoded| {
        if encoded.len() > MAX_FIELD {
            return None;
        }
        serde_json::from_str::<Vec<Cue>>(encoded)
            .ok()
            .filter(|segments| segments.len() <= MAX_SEGMENTS && segments.iter().all(Cue::valid))
    });
    let incomplete = encoded.is_some() && segments.is_none();
    if incomplete {
        log::warn!("Could not store invalid transcription segments");
    }
    for field in ["analysis_type", "length_mode", "analysis_result"] {
        if !fields.contains_key(field) {
            return Err(ApiError::invalid(format!("Required: {field}")));
        }
    }
    let analysis_type = fields["analysis_type"].as_str();
    if !matches!(
        analysis_type,
        "Arbitrary" | "OneOnOne" | "TranscriptCleanup"
    ) && !analysis_type
        .strip_prefix("Custom-")
        .and_then(|id| id.parse::<i64>().ok())
        .is_some_and(|id| id > 0 || crate::store::is_v4_template(id))
    {
        return Err(ApiError::invalid("Некорректный тип отчёта."));
    }
    if !matches!(
        fields["length_mode"].as_str(),
        "Bullet" | "Short" | "Medium" | "Long" | "Standard"
    ) {
        return Err(ApiError::invalid("Некорректный объём отчёта."));
    }
    if fields
        .get("source_kind")
        .is_some_and(|kind| !matches!(kind.as_str(), "audio" | "text"))
    {
        return Err(ApiError::invalid("Некорректный тип источника."));
    }
    let report_empty = fields["analysis_result"].trim().is_empty();
    if report_empty {
        if transcript_id.is_some()
            || !fields
                .get("transcription")
                .is_some_and(|text| !text.trim().is_empty())
        {
            return Err(ApiError::invalid("Нужен текст отчёта или расшифровки."));
        }
        fields.insert("analysis_result".into(), String::new());
    }
    if fields
        .get("analysis_type_label")
        .is_some_and(|s| s.chars().count() > 80)
    {
        return Err(ApiError::invalid(
            "Название шаблона должно содержать до 80 символов.",
        ));
    }
    let mut row = Map::new();
    for (name, text) in &fields {
        let item = match name.as_str() {
            "transcription_elapsed_seconds"
            | "transcription_cost_usd"
            | "diarization_elapsed_seconds" => {
                let number: f64 = text
                    .parse()
                    .map_err(|_| ApiError::invalid(format!("Invalid number: {name}")))?;
                if !number.is_finite() {
                    return Err(ApiError::invalid(format!("Invalid number: {name}")));
                }
                json!(number)
            }
            "report_word_count" | "diarization_speakers" => json!(text
                .parse::<i64>()
                .map_err(|_| ApiError::invalid(format!("Invalid number: {name}")))?),
            "transcription_partial" | "report_was_compressed" | "report_was_truncated" => {
                json!(flag(&fields, name)?)
            }
            _ => json!(text),
        };
        row.insert(name.clone(), item);
    }
    // Older clients may save a text report in a separate request. A route is
    // diagnostic metadata, not permission. Never trust a client-supplied URL,
    // revision or secret; keep unknown provenance NULL instead of fabricating it.
    row.remove("report_route");
    row.remove("cleanup_route");
    row.remove("capture_partial");
    if !report_empty {
        if let (Some(model), Some(receipt)) = (
            fields.get("analysis_model_used"),
            fields
                .get("text_route")
                .and_then(|v| serde_json::from_str::<Value>(v).ok()),
        ) {
            let config = state.settings.config()?;
            if let Ok(route) = providers::resolve_route(&config.provider, model) {
                let canonical = json!(route);
                if canonical == receipt {
                    row.insert("report_route".into(), canonical);
                }
            }
        }
    }
    if let Some(id) = transcript_id {
        let updated = state
            .database(move |db| db.attach_report(id, &Value::Object(row)))
            .await?;
        if !updated {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Не удалось обновить запись расшифровки.".into(),
            ));
        }
        return Ok(Json(json!({"status":"success","id":id})));
    }
    let id = state
        .database(move |db| {
            db.save_analysis_with_segments(&Value::Object(row), &segments.unwrap_or_default())
        })
        .await?;
    Ok(Json(
        json!({"status":"success","id":id,"segments_saved":!incomplete}),
    ))
}

#[derive(Deserialize)]
struct HistoryQuery {
    #[serde(default)]
    unfiled: bool,
    folder_id: Option<i64>,
    oldest: Option<bool>,
    limit: Option<i64>,
    offset: Option<i64>,
    q: Option<String>,
}

async fn history(
    State(state): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let rows = state
        .database(move |db| {
            db.history_in(
                query.limit.unwrap_or(50).clamp(1, 200),
                query.offset.unwrap_or_default().max(0),
                query.q.as_deref(),
                query.oldest.unwrap_or(false),
                query.folder_id,
                query.unfiled,
            )
        })
        .await?;
    Ok(Json(json!({"status":"success","history":rows})))
}

/// Full-text search across every transcript, including records saved before
/// segments existed. A hit inside a segment carries that segment's timecode.
async fn transcript_search(
    State(state): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> ApiResult<Json<Value>> {
    let text = query.q.as_deref().unwrap_or_default().trim().to_owned();
    if text.is_empty() {
        return Ok(Json(json!({"status":"success","results":[]})));
    }
    let results = state
        .database(move |db| {
            db.search_in(
                &text,
                query.limit.unwrap_or(50).clamp(1, 200),
                query.offset.unwrap_or_default().max(0),
                query.folder_id,
            )
        })
        .await?;
    Ok(Json(json!({"status":"success","results":results})))
}

/// Conversation structure for one record. Descriptive only: it reports how the time
/// was divided, never a score for a participant.
async fn conversation_stats(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let cues = state
        .database(move |db| {
            if db.get_analysis(id)?.is_none() {
                return Ok(None);
            }
            db.get_segments(id).map(Some)
        })
        .await?
        .ok_or_else(|| ApiError::not_found("Запись не найдена."))?;
    Ok(Json(
        json!({"status":"success","stats":crate::stats::summary(&cues)}),
    ))
}

async fn history_segments(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let segments = state
        .database(move |db| db.get_indexed_segments(id))
        .await?;
    Ok(Json(json!({"segments": segments})))
}

fn missing() -> ApiError {
    ApiError::not_found("Analysis not found")
}

async fn analysis(state: &AppState, id: i64) -> ApiResult<Value> {
    state
        .database(move |db| db.get_analysis(id))
        .await?
        .ok_or_else(missing)
}

async fn detail(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let mut record = analysis(&state, id).await?;
    let subtitles = if record["source_kind"] == "text" {
        "unavailable"
    } else if state.database(move |db| db.has_segments(id)).await? {
        "exact"
    } else if record["transcription"]
        .as_str()
        .is_some_and(export::has_legacy_timecodes)
    {
        "approximate"
    } else {
        "unavailable"
    };
    if let Some(map) = record.as_object_mut() {
        map.remove("worker_token");
    }
    record["subtitle_timing"] = json!(subtitles);
    Ok(Json(json!({"status":"success","analysis":record})))
}

#[derive(Deserialize)]
struct Rename {
    title: Option<String>,
}

async fn rename(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(payload): Json<Rename>,
) -> ApiResult<Json<Value>> {
    let result = state
        .database(
            move |db| match db.rename_analysis(id, payload.title.as_deref()) {
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                result => result.map(Some),
            },
        )
        .await?
        .ok_or_else(missing)?;
    Ok(Json(json!({"status":"success","title":result})))
}

async fn delete(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    match state
        .database(move |db| db.delete_analysis_if_idle(id))
        .await?
    {
        None => {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "Расшифровка ещё выполняется.".into(),
            ))
        }
        Some(false) => return Err(missing()),
        Some(true) => (),
    }
    Ok(Json(
        json!({"status":"success","message":"Analysis deleted"}),
    ))
}

async fn templates(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(
        json!({"templates":state.database(|db| db.list_templates()).await?}),
    ))
}

#[derive(Deserialize)]
struct Template {
    name: String,
    prompt: String,
}

async fn save_template(
    state: &AppState,
    id: Option<i64>,
    body: Template,
) -> ApiResult<Json<Value>> {
    let name = body.name.trim().to_owned();
    let prompt = body.prompt;
    if !(1..=80).contains(&name.chars().count())
        || prompt.trim().is_empty()
        || prompt.chars().count() > 12000
    {
        return Err(ApiError::invalid(
            "Проверьте название и инструкции шаблона.",
        ));
    }
    let template = state
        .database(move |db| match db.save_template(&name, &prompt, id) {
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            result => result.map(Some),
        })
        .await?
        .ok_or_else(|| ApiError::not_found("Шаблон не найден."))?;
    Ok(Json(json!({"template":template})))
}

async fn create_template(
    State(app): State<AppState>,
    Json(body): Json<Template>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    Ok((StatusCode::CREATED, save_template(&app, None, body).await?))
}

async fn update_template(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Template>,
) -> ApiResult<Json<Value>> {
    save_template(&app, Some(id), body).await
}

async fn delete_template(
    State(app): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if !app.database(move |db| db.delete_template(id)).await? {
        return Err(ApiError::not_found("Шаблон не найден."));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn retry_report(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let record = analysis(&state, id).await?;
    let mut fields = super::Fields::new();
    for key in ["analysis_type", "length_mode", "analysis_model"] {
        // Never use a previous connection/model to silently authorize another request.
        if let Some(v) = body[key].as_str().or_else(|| {
            if key == "analysis_model" {
                None
            } else {
                record[key].as_str()
            }
        }) {
            fields.insert(key.into(), v.into());
        }
    }
    let config = state.settings.config()?;
    let report = super::ReportRequest::from_fields(&state, &fields, &config).await?;
    super::require_text_route(&config, &report.model, body.get("confirmed_text_route"))?;
    let token = uuid::Uuid::new_v4().to_string();
    // Claim and execute inside the same detached task. A disconnected HTTP caller
    // must not strand a pending report between those operations.
    tokio::spawn(async move{
        let tok=token.clone();
        let text=state.database(move|db| db.begin_saved_report(id,&tok)).await?
            .ok_or_else(||ApiError(StatusCode::CONFLICT,"Отчёт уже запрошен, готов или текста больше нет.".into()))?;
        match tokio::time::timeout(std::time::Duration::from_secs(600),report.execute_indexed(&state,&config,id,&text)).await {
            Ok(Ok((execution,meta)))=>{
                let (data,content)=(meta.clone(),execution.content.clone());
                if !state.database(move|db|db.finish_saved_report(id,&token,&content,&data)).await?{
                    return Err(ApiError(StatusCode::CONFLICT,"Запись изменилась.".into()));
                }
                Ok(Json(json!({"status":"success","history_id":id,"analysis":execution.content,"report_status":"ready","metadata":meta})))
            },
            other=>{
                let code=if other.is_err(){"timeout"}else{"provider_unavailable"};
                state.database(move|db|db.fail_saved_report(&token,code)).await?;
                if config.provider.text_provider == "ollama" {
                    if let Ok(Err(error)) = other {
                        if error.0 == StatusCode::SERVICE_UNAVAILABLE {
                            return Err(error);
                        }
                    }
                }
                Err(ApiError::unavailable("Отчёт не сформирован. Текст расшифровки сохранён.".into()))
            }
        }
    }).await.map_err(ApiError::internal)?
}

async fn variant(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    form: Multipart,
) -> ApiResult<Json<Value>> {
    let (fields, _) = read_form(form, 0).await?;
    let kind = match fields.get("variant_type").map(String::as_str) {
        Some("summary") => "summary",
        Some("deep_dive") => "deep_dive",
        Some(_) => return Err(ApiError::bad_request("Invalid variant type")),
        None => return Err(ApiError::invalid("variant_type is required")),
    };
    let force = flag(&fields, "force")?;
    let cache_only = flag(&fields, "cache_only")?;
    if force && cache_only {
        return Err(ApiError::bad_request(
            "Нельзя одновременно запросить кэш и создать новый вариант.",
        ));
    }
    if !force {
        if let Some(cached) = app
            .database(move |db| db.get_variant(id, kind, Some(VARIANT_PROMPT_VERSION)))
            .await?
        {
            return Ok(Json(
                json!({"status":"success","variant":cached,"cached":true}),
            ));
        }
    }

    let record = analysis(&app, id).await?;
    if record["report_stale"] == 1 || record["analysis_result"].as_str().is_none_or(str::is_empty) {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Сначала сформируйте отчёт по текущей расшифровке.".into(),
        ));
    }
    let revision = record["revision"].as_i64().unwrap_or_default();
    let confirmed = fields
        .get("confirmed_text_route")
        .and_then(|r| serde_json::from_str(r).ok());
    if cache_only || confirmed.is_none() {
        return Err(ApiError::route_confirmation());
    }
    let config = app.settings.config()?;
    let model = config.model(None)?;
    super::require_text_route(&config, &model, confirmed.as_ref())?;
    let result = providers::variant(
        &config.provider,
        kind,
        record["analysis_result"].as_str().unwrap_or_default(),
        record["transcription"].as_str(),
        &model,
    )
    .await
    .map_err(ApiError::unavailable)?;
    let data = json!({
        "text_route":result.route,
        "content": result.content.trim(),
        "model_requested": result.requested_model,
        "model_used": result.used_model,
        "fallback_reason": result.fallback_reason,
        "prompt_version": VARIANT_PROMPT_VERSION
    });
    let row = app
        .database(move |db| db.save_variant(id, kind, revision, &data))
        .await?
        .ok_or_else(|| {
            ApiError(
                StatusCode::CONFLICT,
                "Встреча изменилась во время обработки. Откройте её заново.".into(),
            )
        })?;
    Ok(Json(
        json!({"status":"success","variant":row,"cached":false}),
    ))
}

async fn chat_history(State(app): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    analysis(&app, id).await?;
    let messages = app.database(move |db| db.get_chat_history(id, 50)).await?;
    Ok(Json(json!({"messages":messages})))
}

async fn chat(
    State(app): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let message = body["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::invalid("Сообщение не может быть пустым"))?
        .to_owned();
    let config = app.settings.config()?;
    let model = config.model(Some(&config.chat_model))?;
    super::require_text_route(&config, &model, body.get("confirmed_text_route"))?;
    let record = analysis(&app, id).await?;
    let recent = app.database(move |db| db.get_chat_history(id, 18)).await?;
    let history: Vec<ChatMessage> =
        serde_json::from_value(json!(recent)).map_err(ApiError::internal)?;
    let response = providers::chat(
        &config.provider,
        record["transcription"].as_str(),
        record["analysis_result"].as_str().unwrap_or_default(),
        &history,
        &message,
        &model,
    )
    .await
    .map_err(|error| match error {
        ChatError::Invalid(message) => ApiError::invalid(message),
        ChatError::Unavailable(message) => ApiError::unavailable(message),
        ChatError::Upstream => ApiError(
            StatusCode::BAD_GATEWAY,
            "Модель временно недоступна. Попробуйте позже.".into(),
        ),
    })?;
    let reply = response.content.trim().to_owned();
    let stored_reply = reply.clone();
    let stored_model = response.used_model.clone();
    let route = json!(&response.route).to_string();
    let count = app
        .database(move |db| {
            if !db.save_chat_with_route(id, &message, &stored_reply, &stored_model, Some(&route))? {
                return Ok(None);
            }
            Ok(Some(db.get_chat_history(id, 50)?.len()))
        })
        .await?
        .ok_or_else(missing)?;
    Ok(Json(
        json!({"reply":reply,"text_route":response.route,"model_used":response.used_model,"messages_count":count}),
    ))
}

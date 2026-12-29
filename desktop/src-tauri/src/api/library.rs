use super::*;
use crate::store::library::Edit;
use serde::Deserialize;

pub(super) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/library", get(library).put(preferences))
        .route("/api/folders", post(folder))
        .route("/api/folders/{id}", axum::routing::delete(remove))
        .route("/api/history/{id}/folder", axum::routing::put(move_meeting))
        .route(
            "/api/history/{id}/edit",
            post(edit).layer(DefaultBodyLimit::max(2 * MAX_FIELD)),
        )
        .route("/api/history/{id}/audio", get(playback))
}
async fn library(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    Ok(Json(state.database(Store::library).await?))
}
#[derive(Deserialize)]
struct Preferences {
    mcp: bool,
    retain_audio: bool,
    shared: Vec<i64>,
}
async fn preferences(
    State(state): State<AppState>,
    Json(p): Json<Preferences>,
) -> ApiResult<StatusCode> {
    state
        .database(move |db| db.preferences(p.mcp, p.retain_audio, p.shared))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct Folder {
    id: Option<i64>,
    name: String,
}
async fn folder(State(state): State<AppState>, Json(p): Json<Folder>) -> ApiResult<Json<Value>> {
    let name = p.name.trim().to_owned();
    if !(1..=80).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err(ApiError::invalid("Введите название до 80 символов."));
    }
    let id = state
        .database(move |db| db.folder(p.id, &name))
        .await?
        .ok_or_else(|| ApiError::bad_request("Папка уже существует или была удалена."))?;
    Ok(Json(json!({"id":id})))
}
async fn remove(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<i64>,
) -> ApiResult<StatusCode> {
    state.database(move |db| db.remove_folder(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct Destination {
    folder_id: Option<i64>,
}
async fn move_meeting(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<i64>,
    Json(dest): Json<Destination>,
) -> ApiResult<StatusCode> {
    if !state
        .database(move |db| db.move_meeting(id, dest.folder_id))
        .await?
    {
        return Err(ApiError::not_found("Запись или папка удалена."));
    }
    Ok(StatusCode::NO_CONTENT)
}
#[derive(Deserialize)]
struct Update {
    revision: i64,
    #[serde(flatten)]
    edit: Edit,
}
async fn edit(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<i64>,
    Json(update): Json<Update>,
) -> ApiResult<StatusCode> {
    if !state
        .database(move |db| db.edit(id, update.revision, update.edit))
        .await?
    {
        return Err(ApiError(StatusCode::CONFLICT,"Не удалось применить правку. Проверьте текст, дождитесь завершения обработки или откройте встречу заново.".into()));
    }
    Ok(StatusCode::NO_CONTENT)
}
async fn playback(
    State(state): State<AppState>,
    RoutePath(id): RoutePath<i64>,
) -> ApiResult<Response> {
    let bytes = state
        .database(move |db| db.playback(id))
        .await?
        .ok_or_else(|| ApiError::not_found("Аудио недоступно."))?;
    Ok((
        [
            (header::CONTENT_TYPE, "audio/mpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response())
}

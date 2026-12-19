use crate::diagnostics::collect_diagnostics;
use crate::extractor::{
    diagnostic_message, error_action, extract_info, friendly_error, inspect_entries,
    validate_browser_choice, validated_cookie_file,
};
use crate::health_platforms::check_all_platforms;
#[cfg(windows)]
use crate::mediaops::CREATE_NO_WINDOW;
use crate::mediaops::{validate_clip_range, AUDIO_FILENAME_TEMPLATES};
use crate::queue::{validate_save_dir_path, QueueManager};
use crate::storage::{is_allowed_path, safe_filename, validate_url_not_private};
use crate::yt_dlp_manager::{YtDlpError, YtDlpManager, YtDlpSource};
use axum::{
    body::Body,
    extract::{Path as AxumPath, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{delete, get, post},
    Json, Router,
};
use bytes::Bytes;
use futures_util::{future::join_all, stream::Stream};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::convert::Infallible;
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;
use x1t_core::ud_types::{
    DownloadFormat, InfoRequest, PreviewEntry, PreviewRequest, QueueAddRequest, SettingsSyncRequest,
};

#[derive(Clone)]
pub struct AppState {
    pub queue: QueueManager,
    pub yt_dlp: YtDlpManager,
}

#[derive(Deserialize)]
pub struct OpenFolderRequest {
    pub path: Option<String>,
}

#[derive(Deserialize)]
pub struct DiagnosticsQuery {
    pub app_version: Option<String>,
}

#[derive(Deserialize)]
pub struct StreamQuery {
    pub url: String,
    pub quality: Option<String>,
}

fn api_error(status: StatusCode, detail: Value) -> (StatusCode, Json<Value>) {
    (status, Json(json!({ "detail": detail })))
}

fn structured_error_detail(message: &str, code: &str) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("message".into(), Value::String(message.to_string()));
    obj.insert("code".into(), Value::String(code.to_string()));
    if let Some(action) = error_action(code) {
        obj.insert("action".into(), Value::String(action.to_string()));
    }
    Value::Object(obj)
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/info", post(post_info))
        .route("/api/preview", post(post_preview))
        .route("/api/queue/add", post(post_queue_add))
        .route("/api/queue", get(get_queue))
        .route("/api/queue/stream", get(get_queue_stream))
        .route("/api/queue/clear-finished", post(post_queue_clear_finished))
        .route("/api/queue/{id}", delete(delete_queue_item))
        .route("/api/queue/{id}/pause", post(post_queue_pause))
        .route("/api/queue/{id}/resume", post(post_queue_resume))
        .route("/api/queue/{id}/retry", post(post_queue_retry))
        .route("/api/history", get(get_history).delete(clear_history))
        .route("/api/history/{id}", delete(delete_history_item))
        .route("/api/file/{id}", get(get_file))
        .route("/api/stream", get(get_stream))
        .route("/api/settings", get(get_settings).post(post_settings))
        .route("/api/system/extractor", get(get_system_extractor))
        .route(
            "/api/system/update-extractor",
            post(post_system_update_extractor),
        )
        .route("/api/system/yt-dlp/status", get(get_system_yt_dlp_status))
        .route("/api/system/yt-dlp/update", post(post_system_yt_dlp_update))
        .route("/api/system/diagnostics", get(get_system_diagnostics))
        .route("/api/health/platforms", get(get_health_platforms))
        .route("/api/open-folder", post(post_open_folder))
        .with_state(state)
}

async fn health() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

async fn post_info(
    State(state): State<AppState>,
    Json(body): Json<InfoRequest>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !validate_url_not_private(&body.url).await {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("Invalid or private URL not allowed".into()),
        ));
    }
    if let Err(err) = state.yt_dlp.ensure_yt_dlp().await {
        return Err(api_error(
            StatusCode::BAD_GATEWAY,
            structured_error_detail(&err, "YTDLP_MISSING"),
        ));
    }
    let cookies = state.queue.cookie_prefs().await;
    match extract_info(&body.url, &cookies).await {
        Ok(info) => Ok(Json(serde_json::to_value(info).unwrap_or(Value::Null))),
        Err(err) => {
            let (code, msg) = diagnostic_message(&err, &body.url);
            let friendly = friendly_error(&err, &body.url);
            Err(api_error(
                StatusCode::BAD_REQUEST,
                structured_error_detail(friendly.as_deref().unwrap_or(&msg), code),
            ))
        }
    }
}

async fn post_preview(
    State(state): State<AppState>,
    Json(body): Json<PreviewRequest>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    if body.urls.len() > 10 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("Up to 10 links can be previewed at once".into()),
        ));
    }
    let mut urls = Vec::new();
    let mut seen_input = HashSet::new();
    for raw in body.urls {
        let clean = raw.trim().to_string();
        if !validate_url_not_private(&clean).await {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                Value::String(format!("Invalid or private URL not allowed: {clean}")),
            ));
        }
        if seen_input.insert(clean.clone()) {
            urls.push(clean);
        }
    }
    if urls.is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("No URLs provided".into()),
        ));
    }
    if let Err(err) = state.yt_dlp.ensure_yt_dlp().await {
        return Err(api_error(
            StatusCode::BAD_GATEWAY,
            structured_error_detail(&err, "YTDLP_MISSING"),
        ));
    }

    let cookies = state.queue.cookie_prefs().await;
    let results = join_all(urls.iter().map(|u| inspect_entries(u, &cookies))).await;

    let mut items: Vec<PreviewEntry> = Vec::new();
    let mut seen_urls = HashSet::new();
    let mut failed: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut codes: Vec<&'static str> = Vec::new();

    for (url, res) in urls.into_iter().zip(results) {
        match res {
            Ok(entries) => {
                for entry in entries {
                    if items.len() >= 100 {
                        break;
                    }
                    if seen_urls.insert(entry.url.clone()) {
                        items.push(entry);
                    }
                }
            }
            Err(err) => {
                failed.push(url.clone());
                let (code, msg) = diagnostic_message(&err, &url);
                codes.push(code);
                let friendly = friendly_error(&err, &url);
                let text = friendly.unwrap_or(msg);
                if !errors.contains(&text) {
                    errors.push(text);
                }
            }
        }
    }

    if items.is_empty() {
        let message = if errors.is_empty() {
            "Could not inspect any link".into()
        } else {
            errors.join(" · ")
        };
        let action_code = codes
            .iter()
            .copied()
            .find(|c| error_action(c).is_some())
            .or_else(|| codes.first().copied())
            .unwrap_or("UNKNOWN");
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            structured_error_detail(&message, action_code),
        ));
    }

    let mut resp = serde_json::Map::new();
    resp.insert(
        "items".into(),
        serde_json::to_value(items).unwrap_or_else(|_| Value::Array(Vec::new())),
    );
    if !failed.is_empty() {
        resp.insert("failed".into(), json!(failed));
    }
    Ok(Json(Value::Object(resp)))
}

async fn post_queue_add(
    State(state): State<AppState>,
    Json(body): Json<QueueAddRequest>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    let mut urls = Vec::new();
    if let Some(ref list) = body.urls {
        for u in list {
            urls.push(u.clone());
        }
    }
    if let Some(ref single) = body.url {
        if !urls.contains(single) {
            urls.push(single.clone());
        }
    }
    let clean_urls: Vec<String> = urls
        .into_iter()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    if clean_urls.is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("No URLs provided".into()),
        ));
    }
    if let Err(err) = validate_clip_range(body.start_time.as_deref(), body.end_time.as_deref()) {
        return Err(api_error(StatusCode::BAD_REQUEST, Value::String(err)));
    }
    for u in &clean_urls {
        if !validate_url_not_private(u).await {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                Value::String(format!("Invalid or private URL not allowed: {u}")),
            ));
        }
    }

    let single = clean_urls.len() == 1;
    let mut job_ids = Vec::with_capacity(clean_urls.len());
    for u in clean_urls {
        let jid = state.queue.add_url(u, &body, single).await;
        job_ids.push(jid);
    }
    let count = job_ids.len();
    Ok(Json(json!({ "job_ids": job_ids, "count": count })))
}

async fn get_queue(State(state): State<AppState>) -> Json<Value> {
    let jobs = state.queue.snapshot().await;
    Json(json!({ "jobs": jobs }))
}

async fn get_queue_stream(
    State(state): State<AppState>,
) -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
    let (initial, mut rx) = state.queue.subscribe().await;
    let mut shutdown_rx = state.queue.subscribe_shutdown();
    let queue = state.queue.clone();

    let stream = async_stream_channel(initial, move |tx| async move {
        loop {
            tokio::select! {
                recv = rx.recv() => {
                    match recv {
                        Ok(payload) => {
                            if tx.send(Ok(Event::default().data(payload))).await.is_err() {
                                break;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {
                            let snapshot = queue.snapshot_json().await;
                            if tx.send(Ok(Event::default().data(snapshot))).await.is_err() {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

fn async_stream_channel<F, Fut>(
    initial_data: String,
    worker: F,
) -> impl Stream<Item = std::result::Result<Event, Infallible>>
where
    F: FnOnce(tokio::sync::mpsc::Sender<std::result::Result<Event, Infallible>>) -> Fut
        + Send
        + 'static,
    Fut: std::future::Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    let _ = tx.try_send(Ok(Event::default().data(initial_data)));
    tokio::spawn(worker(tx));
    tokio_stream::wrappers::ReceiverStream::new(rx)
}

async fn delete_queue_item(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    if Uuid::parse_str(&id).is_err() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("Invalid job_id".into()),
        ));
    }
    let existed = state.queue.cancel(&id).await;
    Ok(Json(json!({ "cancelled": existed, "job_id": id })))
}

async fn post_queue_pause(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    match state.queue.pause(&id).await {
        Some(paused) => Ok(Json(json!({ "paused": paused, "job_id": id }))),
        None => Err(api_error(
            StatusCode::NOT_FOUND,
            Value::String("Job not found".into()),
        )),
    }
}

async fn post_queue_resume(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    match state.queue.resume(&id).await {
        Some(resumed) => Ok(Json(json!({ "resumed": resumed, "job_id": id }))),
        None => Err(api_error(
            StatusCode::NOT_FOUND,
            Value::String("Job not found".into()),
        )),
    }
}

async fn post_queue_retry(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    match state.queue.retry(&id).await {
        Some(retried) => Ok(Json(json!({ "retried": retried, "job_id": id }))),
        None => Err(api_error(
            StatusCode::NOT_FOUND,
            Value::String("Job not found".into()),
        )),
    }
}

async fn post_queue_clear_finished(State(state): State<AppState>) -> Json<Value> {
    let cleared = state.queue.clear_finished().await;
    Json(json!({ "cleared": cleared }))
}

async fn get_history(State(state): State<AppState>) -> Json<Value> {
    let items = state.queue.history().list();
    Json(json!({ "items": items }))
}

async fn delete_history_item(
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    match state.queue.history().delete(&id) {
        Ok(true) => Ok(Json(json!({ "deleted": true, "id": id }))),
        Ok(false) => Err(api_error(
            StatusCode::NOT_FOUND,
            Value::String("History item not found".into()),
        )),
        Err(e) => Err(api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Value::String(e.to_string()),
        )),
    }
}

async fn clear_history(
    State(state): State<AppState>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    match state.queue.history().clear() {
        Ok(cleared) => Ok(Json(json!({ "cleared": cleared }))),
        Err(e) => Err(api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            Value::String(e.to_string()),
        )),
    }
}

async fn get_file(State(state): State<AppState>, AxumPath(id): AxumPath<String>) -> Response {
    let Some(item) = state.queue.get_item(&id).await else {
        return api_error(StatusCode::NOT_FOUND, Value::String("Job not found".into()))
            .into_response();
    };
    if item.status != "completed" && item.status != "done" {
        return api_error(StatusCode::ACCEPTED, Value::String("Not ready yet".into()))
            .into_response();
    }
    let Some(filepath) = item.filename.as_deref() else {
        return api_error(
            StatusCode::NOT_FOUND,
            Value::String("File not found".into()),
        )
        .into_response();
    };
    let path = Path::new(filepath);
    let Ok(mut file) = tokio::fs::File::open(path).await else {
        return api_error(
            StatusCode::NOT_FOUND,
            Value::String("File not found".into()),
        )
        .into_response();
    };

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or(match item.format {
            DownloadFormat::Mp3 => "mp3",
            DownloadFormat::Mp4 => "mp4",
            DownloadFormat::M4a => "m4a",
            DownloadFormat::Opus => "opus",
            DownloadFormat::Images => "zip",
        });
    let title = item.title.as_deref().unwrap_or("download");
    let download_name = safe_filename(title, ext);
    let encoded_name =
        percent_encoding::utf8_percent_encode(&download_name, percent_encoding::NON_ALPHANUMERIC)
            .to_string();

    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(16);
    tokio::spawn(async move {
        let mut buf = vec![0u8; 64 * 1024];
        loop {
            match file.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => {
                    if tx
                        .send(Ok(Bytes::copy_from_slice(&buf[..n])))
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
                Err(err) => {
                    let _ = tx.send(Err(err)).await;
                    break;
                }
            }
        }
    });

    let mut headers = HeaderMap::new();
    if let Ok(ct) = "application/octet-stream".parse() {
        headers.insert(header::CONTENT_TYPE, ct);
    }
    if let Ok(cd) =
        format!("attachment; filename=\"{download_name}\"; filename*=utf-8''{encoded_name}").parse()
    {
        headers.insert(header::CONTENT_DISPOSITION, cd);
    }

    (
        StatusCode::OK,
        headers,
        Body::from_stream(tokio_stream::wrappers::ReceiverStream::new(rx)),
    )
        .into_response()
}

async fn get_stream(
    Query(query): Query<StreamQuery>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    if !validate_url_not_private(&query.url).await {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("Invalid or private URL not allowed".into()),
        ));
    }
    let _quality = query.quality.as_deref().unwrap_or("720");
    Err(api_error(
        StatusCode::BAD_REQUEST,
        Value::String(
            "Direct stream unavailable for this resolution (requires FFmpeg merge).".into(),
        ),
    ))
}

async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let settings = state.queue.settings().await;
    Json(serde_json::to_value(settings).unwrap_or(Value::Null))
}

async fn post_settings(
    State(state): State<AppState>,
    Json(body): Json<SettingsSyncRequest>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    if let Some(mc) = body.max_concurrent {
        if !(1..=5).contains(&mc) {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                Value::String("max_concurrent must be between 1 and 5".into()),
            ));
        }
        state.queue.set_max_concurrent(mc).await;
    }
    if let Some(ref tpl) = body.audio_filename_template {
        if !AUDIO_FILENAME_TEMPLATES.contains(&tpl.as_str()) {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                Value::String("Unknown audio filename template".into()),
            ));
        }
        state.queue.set_audio_filename_template(tpl.clone()).await;
    }
    if let Some(ref folder) = body.save_folder {
        if !folder.trim().is_empty() {
            match validate_save_dir_path(folder) {
                Ok(safe) => state.queue.set_save_dir(safe).await,
                Err(err) => return Err(api_error(StatusCode::BAD_REQUEST, Value::String(err))),
            }
        }
    }
    let browser_opt = match body.cookies_from_browser {
        Some(ref b) => match validate_browser_choice(b) {
            Ok(valid) => Some(valid),
            Err(err) => return Err(api_error(StatusCode::BAD_REQUEST, Value::String(err))),
        },
        None => None,
    };
    let file_opt = match body.cookies_file {
        Some(ref f) => match validated_cookie_file(Some(f.as_str())) {
            Ok(valid) => Some(valid),
            Err(err) => return Err(api_error(StatusCode::BAD_REQUEST, Value::String(err))),
        },
        None => None,
    };
    state
        .queue
        .set_cookie_preferences(browser_opt, file_opt)
        .await;

    let settings = state.queue.settings().await;
    Ok(Json(serde_json::to_value(settings).unwrap_or(Value::Null)))
}

async fn get_system_extractor(State(state): State<AppState>) -> Json<Value> {
    let st = state.yt_dlp.status().await;
    let source = match st.source {
        YtDlpSource::Managed => "user",
        YtDlpSource::Bundled => "bundled",
        YtDlpSource::Path => "path",
        YtDlpSource::Missing => "missing",
    };
    let version = st.version.unwrap_or_else(|| "unavailable".into());
    Json(json!({
        "active_version": version,
        "source": source,
        "location": st.path,
        "restart_required": false,
        "user_version": if st.source == YtDlpSource::Managed { Some(version) } else { None },
        "message": st.last_error,
    }))
}

async fn post_system_update_extractor(
    State(state): State<AppState>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    let queue = state.queue.clone();
    match state
        .yt_dlp
        .force_update_if_idle(|| async move { queue.has_active_jobs().await })
        .await
    {
        Ok(res) => Ok(Json(json!({
            "active_version": res.version,
            "source": "user",
            "location": res.path,
            "restart_required": false,
            "user_version": res.version,
            "updated": res.updated,
            "latest_version": res.version,
            "message": "yt-dlp updated.",
        }))),
        Err(YtDlpError::Conflict(msg)) => Err(api_error(StatusCode::CONFLICT, Value::String(msg))),
        Err(YtDlpError::Failed(msg)) => Err(api_error(StatusCode::BAD_GATEWAY, Value::String(msg))),
    }
}

#[derive(Deserialize)]
struct YtDlpStatusQuery {
    check_latest: Option<bool>,
}

async fn get_system_yt_dlp_status(
    State(state): State<AppState>,
    Query(query): Query<YtDlpStatusQuery>,
) -> Json<Value> {
    let st = state
        .yt_dlp
        .status_with_latest(query.check_latest.unwrap_or(false))
        .await;
    Json(serde_json::to_value(st).unwrap_or(Value::Null))
}

async fn post_system_yt_dlp_update(
    State(state): State<AppState>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    let queue = state.queue.clone();
    match state
        .yt_dlp
        .force_update_if_idle(|| async move { queue.has_active_jobs().await })
        .await
    {
        Ok(res) => Ok(Json(serde_json::to_value(res).unwrap_or(Value::Null))),
        Err(YtDlpError::Conflict(msg)) => Err(api_error(StatusCode::CONFLICT, Value::String(msg))),
        Err(YtDlpError::Failed(msg)) => Err(api_error(StatusCode::BAD_GATEWAY, Value::String(msg))),
    }
}

async fn get_system_diagnostics(
    State(state): State<AppState>,
    Query(query): Query<DiagnosticsQuery>,
) -> Json<Value> {
    let last = state.queue.last_health().await;
    let ver = query.app_version.as_deref().unwrap_or("unknown");
    Json(collect_diagnostics(ver, &last).await)
}

async fn get_health_platforms(State(state): State<AppState>) -> Json<Value> {
    let cookies = state.queue.cookie_prefs().await;
    let results = check_all_platforms(&cookies).await;
    state.queue.set_last_health(results.clone()).await;
    Json(json!({ "results": results }))
}

async fn post_open_folder(
    State(state): State<AppState>,
    Json(body): Json<OpenFolderRequest>,
) -> std::result::Result<Json<Value>, (StatusCode, Json<Value>)> {
    let settings = state.queue.settings().await;
    let target = body
        .path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| settings.save_folder.clone());

    if !is_allowed_path(&target, &settings.save_folder) {
        return Err(api_error(
            StatusCode::FORBIDDEN,
            Value::String("Path is outside the configured save folder in Settings.".into()),
        ));
    }
    let path = Path::new(&target);
    if !path.is_dir() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            Value::String("Target path is not a directory.".into()),
        ));
    }
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let opened = real.to_string_lossy().into_owned();

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer")
            .arg(&opened)
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }

    Ok(Json(json!({ "opened": opened })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::HistoryStore;
    use std::sync::Arc;
    use tokio::net::TcpListener;
    use uuid::Uuid;

    #[tokio::test]
    async fn post_yt_dlp_update_returns_409_when_job_is_active() {
        let dir = std::env::temp_dir().join(format!("x1t_route_409_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let history = Arc::new(HistoryStore::new(Some(dir.join("history.json"))));
        let yt_dlp = YtDlpManager::with_config(dir.join("bin"), "http://127.0.0.1:1");
        let queue = QueueManager::new_with_yt_dlp(history, Some(dir.join("tmp")), yt_dlp.clone());
        queue.mark_running_for_test("active-job-1").await;

        let app = router(AppState { queue, yt_dlp });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let resp = reqwest::Client::new()
            .post(format!(
                "http://127.0.0.1:{}/api/system/yt-dlp/update",
                addr.port()
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::CONFLICT);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(
            body["detail"].as_str(),
            Some("Wait for active downloads to finish before updating yt-dlp")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

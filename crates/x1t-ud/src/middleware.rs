use axum::{
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;
use subtle::ConstantTimeEq;
use tower_http::cors::{AllowHeaders, AllowOrigin, CorsLayer};

#[derive(Clone)]
pub struct SecurityState {
    pub port: u16,
    pub token: String,
}

fn parse_host_header(raw: &str) -> (&str, &str) {
    if let Some(rest) = raw.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            let port = after.strip_prefix(':').unwrap_or("");
            return (host, port);
        }
        return (raw, "");
    }
    match raw.split_once(':') {
        Some((h, p)) => (h, p),
        None => (raw, ""),
    }
}

pub async fn validate_host_middleware(
    State(state): State<SecurityState>,
    req: Request,
    next: Next,
) -> Response {
    if let Some(raw_host) = req.headers().get(axum::http::header::HOST) {
        if let Ok(host_str) = raw_host.to_str() {
            let trimmed = host_str.trim();
            if !trimmed.is_empty() {
                let (host_name, port_part) = parse_host_header(trimmed);
                let host_lower = host_name.to_ascii_lowercase();
                if !matches!(
                    host_lower.as_str(),
                    "127.0.0.1" | "localhost" | "testserver"
                ) {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "detail": "Invalid Host header" })),
                    )
                        .into_response();
                }
                if !port_part.is_empty() && port_part != state.port.to_string() {
                    return (
                        StatusCode::BAD_REQUEST,
                        Json(json!({ "detail": "Invalid Host header port" })),
                    )
                        .into_response();
                }
            }
        } else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "detail": "Invalid Host header" })),
            )
                .into_response();
        }
    }
    next.run(req).await
}

fn query_token(query: Option<&str>) -> Option<String> {
    let q = query?;
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        if k == "token" {
            return Some(v.into_owned());
        }
    }
    None
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

pub async fn verify_app_token_middleware(
    State(state): State<SecurityState>,
    req: Request,
    next: Next,
) -> Response {
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }

    if !state.token.is_empty() {
        let method = req.method();
        let path = req.uri().path();
        let is_mutating = matches!(
            *method,
            Method::POST | Method::DELETE | Method::PUT | Method::PATCH
        );
        let is_sensitive_get = *method == Method::GET
            && (path == "/api/stream"
                || path.starts_with("/api/stream/")
                || path.starts_with("/api/file/"));

        if is_mutating || is_sensitive_get {
            let header_token = req
                .headers()
                .get("X-App-Token")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let provided = header_token.or_else(|| query_token(req.uri().query()));
            let valid = provided
                .as_deref()
                .is_some_and(|tok| constant_time_eq(tok, &state.token));
            if !valid {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "detail": "Forbidden: invalid or missing X-App-Token" })),
                )
                    .into_response();
            }
        }
    }

    next.run(req).await
}

pub fn build_cors_layer(frontend_origins: &[String]) -> CorsLayer {
    let mut origins: Vec<HeaderValue> = frontend_origins
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();
    if origins.is_empty() {
        if let Ok(a) = HeaderValue::from_str("http://127.0.0.1:3000") {
            origins.push(a);
        }
        if let Ok(b) = HeaderValue::from_str("http://localhost:3000") {
            origins.push(b);
        }
    }
    CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST, Method::DELETE, Method::OPTIONS])
        .allow_headers(AllowHeaders::mirror_request())
}

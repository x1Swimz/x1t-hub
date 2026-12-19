use futures_util::StreamExt;
use serde_json::{json, Value};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;
use x1t_core::ud_types::{DownloadFormat, HistoryItem};
use x1t_ud::start_server_with_paths;

fn temp_test_dir(prefix: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("{prefix}_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn raw_http_get(port: u16, path: &str, host_header: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let status_line = text.lines().next().unwrap_or("");
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (code, text)
}

#[tokio::test]
async fn host_header_and_cors_enforcement() {
    let dir = temp_test_dir("x1t_ud_host");
    let handle = start_server_with_paths(
        "secret-token-123".into(),
        vec!["http://tauri.localhost".into()],
        Some(dir.join("history.json")),
        Some(dir.join("tmp")),
    )
    .await
    .unwrap();
    let port = handle.port();

    // Valid Host header succeeds
    let (code, body) = raw_http_get(port, "/health", &format!("127.0.0.1:{port}")).await;
    assert_eq!(code, 200);
    assert!(body.contains(r#""status":"ok""#));

    // Localhost & testserver without port succeed
    let (code_lh, _) = raw_http_get(port, "/health", "localhost").await;
    assert_eq!(code_lh, 200);
    let (code_ts, _) = raw_http_get(port, "/health", "testserver").await;
    assert_eq!(code_ts, 200);

    // Invalid host -> 400
    let (code_bad_host, body_bad_host) = raw_http_get(port, "/health", "evil.example.com:80").await;
    assert_eq!(code_bad_host, 400);
    assert!(body_bad_host.contains("Invalid Host header"));

    // Wrong port -> 400
    let wrong_port = if port == 65534 { 65533 } else { port + 1 };
    let (code_bad_port, body_bad_port) =
        raw_http_get(port, "/health", &format!("127.0.0.1:{wrong_port}")).await;
    assert_eq!(code_bad_port, 400);
    assert!(body_bad_port.contains("Invalid Host header port"));

    // CORS restricted to frontend_origins
    let client = reqwest::Client::new();
    let allowed = client
        .get(format!("{}/health", handle.base_url()))
        .header("Origin", "http://tauri.localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(
        allowed
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("http://tauri.localhost")
    );

    let disallowed = client
        .get(format!("{}/health", handle.base_url()))
        .header("Origin", "https://attacker.example")
        .send()
        .await
        .unwrap();
    assert!(disallowed
        .headers()
        .get("access-control-allow-origin")
        .is_none());

    handle.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn token_middleware_protects_mutations_and_sensitive_gets() {
    let dir = temp_test_dir("x1t_ud_tok");
    let handle = start_server_with_paths(
        "tok-abc-xyz".into(),
        vec!["http://localhost:3000".into()],
        Some(dir.join("history.json")),
        Some(dir.join("tmp")),
    )
    .await
    .unwrap();
    let base = handle.base_url();
    let client = reqwest::Client::new();

    // Missing token on POST -> 403
    let res = client
        .post(format!("{base}/api/settings"))
        .json(&json!({ "max_concurrent": 2 }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);

    // Wrong token on DELETE -> 403
    let res = client
        .delete(format!("{base}/api/history"))
        .header("X-App-Token", "wrong-token")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);

    // Sensitive GET /api/file/* without token -> 403
    let res = client
        .get(format!("{base}/api/file/some-job"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);

    // Sensitive GET /api/stream without token -> 403
    let res = client
        .get(format!("{base}/api/stream?url=https://example.com"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 403);

    // Sensitive GET /api/file/* WITH token -> passes middleware (404 because job doesn't exist)
    let res = client
        .get(format!("{base}/api/file/some-job"))
        .header("X-App-Token", "tok-abc-xyz")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // Query ?token= also accepted
    let res = client
        .get(format!("{base}/api/file/some-job?token=tok-abc-xyz"))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 404);

    // Valid token on POST /api/settings -> 200
    let save_dir = dir.join("downloads");
    let res = client
        .post(format!("{base}/api/settings"))
        .header("X-App-Token", "tok-abc-xyz")
        .json(&json!({
            "max_concurrent": 4,
            "save_folder": save_dir.to_string_lossy(),
            "audio_filename_template": "{title} ({artist})",
            "cookies_from_browser": "none"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let updated: Value = res.json().await.unwrap();
    assert_eq!(updated["max_concurrent"], 4);
    assert_eq!(updated["audio_filename_template"], "{title} ({artist})");

    // GET /api/settings reflects update
    let fetched: Value = client
        .get(format!("{base}/api/settings"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["max_concurrent"], 4);

    handle.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn history_crud_and_sse_queue_stream() {
    let dir = temp_test_dir("x1t_ud_sse");
    let handle = start_server_with_paths(
        "sse-token".into(),
        vec!["http://localhost:3000".into()],
        Some(dir.join("history.json")),
        Some(dir.join("tmp")),
    )
    .await
    .unwrap();
    let base = handle.base_url();
    let client = reqwest::Client::new();

    // Seed history entries directly via store
    handle
        .queue()
        .history()
        .add(HistoryItem {
            id: "hist-1".into(),
            url: "https://example.com/1".into(),
            title: "First".into(),
            format: DownloadFormat::Mp4,
            quality: "1080".into(),
            label: "mp4".into(),
            platform: Some("YouTube".into()),
            filename: None,
            completed_at: 1_700_000_000_000,
            start_time: None,
            end_time: None,
            preset: None,
            social_bypass: Some(false),
            status: Some("completed".into()),
            error_code: None,
        })
        .unwrap();
    handle
        .queue()
        .history()
        .add(HistoryItem {
            id: "hist-2".into(),
            url: "https://example.com/2".into(),
            title: "Second".into(),
            format: DownloadFormat::Mp3,
            quality: "320".into(),
            label: "mp3".into(),
            platform: Some("YouTube".into()),
            filename: None,
            completed_at: 1_700_000_001_000,
            start_time: None,
            end_time: None,
            preset: None,
            social_bypass: Some(false),
            status: Some("completed".into()),
            error_code: None,
        })
        .unwrap();

    let hist_list: Value = client
        .get(format!("{base}/api/history"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(hist_list["items"].as_array().unwrap().len(), 2);

    let del_one = client
        .delete(format!("{base}/api/history/hist-1"))
        .header("X-App-Token", "sse-token")
        .send()
        .await
        .unwrap();
    assert_eq!(del_one.status().as_u16(), 200);

    let clear_res: Value = client
        .delete(format!("{base}/api/history"))
        .header("X-App-Token", "sse-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(clear_res["cleared"], 1);

    // Connect SSE /api/queue/stream (does not require X-App-Token, matching EventSource)
    let sse_resp = client
        .get(format!("{base}/api/queue/stream"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp.status().as_u16(), 200);
    let mut sse_stream = sse_resp.bytes_stream();

    // First chunk should contain initial snapshot `data: []`
    let first_chunk = tokio::time::timeout(std::time::Duration::from_secs(3), sse_stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let first_text = String::from_utf8_lossy(&first_chunk);
    assert!(first_text.contains("data: []"));

    // Enqueue a job (with non-private public URL) and verify SSE pushes updated snapshot
    let add_res = client
        .post(format!("{base}/api/queue/add"))
        .header("X-App-Token", "sse-token")
        .json(&json!({
            "url": "https://example.com/watch?v=test",
            "format": "mp4",
            "quality": "1080",
            "title": "Sample Clip"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(add_res.status().as_u16(), 200);
    let add_json: Value = add_res.json().await.unwrap();
    let job_id = add_json["job_ids"][0].as_str().unwrap().to_string();

    let next_chunk = tokio::time::timeout(std::time::Duration::from_secs(3), sse_stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let next_text = String::from_utf8_lossy(&next_chunk);
    assert!(next_text.contains(&job_id));
    assert!(next_text.contains("Sample Clip"));

    // Cancel job cleanly
    let cancel_res = client
        .delete(format!("{base}/api/queue/{job_id}"))
        .header("X-App-Token", "sse-token")
        .send()
        .await
        .unwrap();
    assert_eq!(cancel_res.status().as_u16(), 200);

    // Verify clean SSE reconnect returns fresh empty snapshot
    drop(sse_stream);
    let sse_resp2 = client
        .get(format!("{base}/api/queue/stream"))
        .send()
        .await
        .unwrap();
    assert_eq!(sse_resp2.status().as_u16(), 200);
    let mut sse_stream2 = sse_resp2.bytes_stream();
    let reconnect_chunk =
        tokio::time::timeout(std::time::Duration::from_secs(3), sse_stream2.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    assert!(String::from_utf8_lossy(&reconnect_chunk).contains("data: []"));
    drop(sse_stream2);

    handle.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn yt_dlp_endpoints_enforce_token_and_return_status() {
    let dir = temp_test_dir("x1t_ud_ytdlp_api");
    let mgr =
        x1t_ud::yt_dlp_manager::YtDlpManager::with_config(dir.join("bin"), "http://127.0.0.1:1");
    let handle = x1t_ud::start_server_with_manager(
        0,
        "ytdlp-tok".into(),
        vec!["http://localhost:3000".into()],
        Some(dir.join("history.json")),
        Some(dir.join("tmp")),
        mgr,
    )
    .await
    .unwrap();

    let base = handle.base_url();
    let client = reqwest::Client::new();

    // GET /api/system/yt-dlp/status works and reports structured fields
    let st: Value = client
        .get(format!("{base}/api/system/yt-dlp/status"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(st.get("installed").and_then(Value::as_bool).is_some());
    assert!(st.get("source").and_then(Value::as_str).is_some());
    assert_eq!(st.get("updating").and_then(Value::as_bool), Some(false));

    // POST /api/system/yt-dlp/update without token -> 403
    let unauth = client
        .post(format!("{base}/api/system/yt-dlp/update"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 403);

    handle.shutdown().await;
    let _ = std::fs::remove_dir_all(&dir);
}

//! Universal Downloader Axum/Tokio HTTP & SSE server.

pub mod diagnostics;
pub mod extractor;
pub mod health_platforms;
pub mod history;
pub mod mediaops;
pub mod middleware;
pub mod music;
pub mod queue;
pub mod routes;
pub mod storage;
pub mod yt_dlp_manager;

use crate::history::HistoryStore;
use crate::middleware::{
    build_cors_layer, validate_host_middleware, verify_app_token_middleware, SecurityState,
};
use crate::queue::QueueManager;
use crate::routes::AppState;
use crate::yt_dlp_manager::YtDlpManager;
use axum::middleware as axum_mw;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;

/// Handle to a running Universal Downloader server bound on `127.0.0.1:<port>`.
pub struct UdServerHandle {
    addr: SocketAddr,
    queue: QueueManager,
    yt_dlp: YtDlpManager,
    shutdown_tx: Option<oneshot::Sender<()>>,
    cleanup_tx: watch::Sender<bool>,
    server_task: Option<JoinHandle<()>>,
}

impl UdServerHandle {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    pub fn queue(&self) -> &QueueManager {
        &self.queue
    }

    pub fn yt_dlp(&self) -> &YtDlpManager {
        &self.yt_dlp
    }

    /// Gracefully shut down the HTTP server, stop periodic cleanup, and terminate active subprocesses.
    pub async fn shutdown(mut self) {
        let _ = self.cleanup_tx.send(true);
        self.queue.shutdown_all().await;
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(mut handle) = self.server_task.take() {
            tokio::select! {
                _ = &mut handle => {}
                _ = tokio::time::sleep(std::time::Duration::from_secs(2)) => {
                    handle.abort();
                    let _ = handle.await;
                }
            }
        }
    }
}

impl Drop for UdServerHandle {
    fn drop(&mut self) {
        let _ = self.cleanup_tx.send(true);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

/// Start the Universal Downloader Axum server on a specific port (0 picks an ephemeral port)
/// with optional custom history and temp directory paths.
pub async fn start_server_with_options(
    port: u16,
    token: String,
    frontend_origins: Vec<String>,
    history_path: Option<PathBuf>,
    tmp_dir: Option<PathBuf>,
) -> anyhow::Result<UdServerHandle> {
    start_server_with_manager(
        port,
        token,
        frontend_origins,
        history_path,
        tmp_dir,
        YtDlpManager::new(),
    )
    .await
}

pub async fn start_server_with_manager(
    port: u16,
    token: String,
    frontend_origins: Vec<String>,
    history_path: Option<PathBuf>,
    tmp_dir: Option<PathBuf>,
    yt_dlp: YtDlpManager,
) -> anyhow::Result<UdServerHandle> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let addr = listener.local_addr()?;
    let bound_port = addr.port();

    let history = Arc::new(HistoryStore::new(history_path));
    let queue = QueueManager::new_with_yt_dlp(history, tmp_dir, yt_dlp.clone());
    let _ = tokio::fs::create_dir_all(queue.tmp_dir()).await;

    let app_state = AppState {
        queue: queue.clone(),
        yt_dlp: yt_dlp.clone(),
    };
    let security = SecurityState {
        port: bound_port,
        token,
    };

    let app = routes::router(app_state)
        .layer(axum_mw::from_fn_with_state(
            security.clone(),
            verify_app_token_middleware,
        ))
        .layer(build_cors_layer(&frontend_origins))
        .layer(axum_mw::from_fn_with_state(
            security,
            validate_host_middleware,
        ));

    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let (cleanup_tx, mut cleanup_rx) = watch::channel(false);

    let cleanup_queue = queue.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(15 * 60));
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    cleanup_queue.cleanup_old_tmp().await;
                }
                _ = cleanup_rx.changed() => {
                    if *cleanup_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });

    let queue_on_shutdown = queue.clone();
    let server_task = tokio::spawn(async move {
        let server = axum::serve(listener, app).with_graceful_shutdown(async move {
            let _ = shutdown_rx.await;
            queue_on_shutdown.shutdown_all().await;
        });
        if let Err(err) = server.await {
            tracing::error!("x1t-ud server exited with error: {err}");
        }
    });

    Ok(UdServerHandle {
        addr,
        queue,
        yt_dlp,
        shutdown_tx: Some(shutdown_tx),
        cleanup_tx,
        server_task: Some(server_task),
    })
}

/// Start the Universal Downloader Axum server on `127.0.0.1:0` with a custom history/temp location.
pub async fn start_server_with_paths(
    token: String,
    frontend_origins: Vec<String>,
    history_path: Option<PathBuf>,
    tmp_dir: Option<PathBuf>,
) -> anyhow::Result<UdServerHandle> {
    start_server_with_options(0, token, frontend_origins, history_path, tmp_dir).await
}

/// Start the Universal Downloader Axum server on `127.0.0.1:0`.
pub async fn start_server(
    token: String,
    frontend_origins: Vec<String>,
) -> anyhow::Result<UdServerHandle> {
    start_server_with_options(0, token, frontend_origins, None, None).await
}

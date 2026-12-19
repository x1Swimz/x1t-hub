use std::process::ExitCode;
use x1t_ud::start_server_with_options;

fn parse_port() -> u16 {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--port" {
            if let Some(val) = args.next() {
                if let Ok(p) = val.parse::<u16>() {
                    return p;
                }
            }
        } else if let Some(val) = arg.strip_prefix("--port=") {
            if let Ok(p) = val.parse::<u16>() {
                return p;
            }
        }
    }
    for key in ["BACKEND_PORT", "PORT"] {
        if let Ok(val) = std::env::var(key) {
            if let Ok(p) = val.trim().parse::<u16>() {
                return p;
            }
        }
    }
    8000
}

#[tokio::main]
async fn main() -> ExitCode {
    let port = parse_port();
    let token = std::env::var("APP_SESSION_TOKEN").unwrap_or_default();
    let origins: Vec<String> = std::env::var("FRONTEND_ORIGIN")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let handle = match start_server_with_options(port, token, origins, None, None).await {
        Ok(h) => h,
        Err(err) => {
            eprintln!("error: failed to bind x1t-ud server: {err}");
            return ExitCode::from(1);
        }
    };

    let yt_dlp = handle.yt_dlp().clone();
    if !yt_dlp.is_installed() {
        tokio::spawn(async move {
            let _ = yt_dlp.ensure_yt_dlp().await;
        });
    }

    if tokio::signal::ctrl_c().await.is_err() {
        handle.shutdown().await;
        return ExitCode::from(1);
    }
    handle.shutdown().await;
    ExitCode::SUCCESS
}

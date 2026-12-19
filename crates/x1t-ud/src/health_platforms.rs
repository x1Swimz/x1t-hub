use crate::extractor::{classify_error, diagnostic_message, extract_info, CookiePreferences};
use futures_util::future::join_all;
use std::time::{Duration, Instant};
use x1t_core::ud_types::PlatformHealthResult;

const SAMPLES: &[(&str, &str)] = &[
    (
        "tiktok",
        "https://www.tiktok.com/@lucasvisual/photo/7508048429776407830",
    ),
    ("instagram", "https://www.instagram.com/p/DJFnRpMuuAm/"),
    ("youtube", "https://www.youtube.com/watch?v=jNQXAC9IVRw"),
];

const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

async fn probe_one(platform: &str, url: &str, cookies: &CookiePreferences) -> PlatformHealthResult {
    let started = Instant::now();
    let mut res = PlatformHealthResult {
        platform: platform.into(),
        url: url.into(),
        ok: false,
        error_code: None,
        detail: None,
        duration_ms: None,
        media_type: None,
        title: None,
    };

    match tokio::time::timeout(PROBE_TIMEOUT, extract_info(url, cookies)).await {
        Ok(Ok(info)) => {
            res.ok = true;
            res.media_type = Some(info.media_type);
            res.title = Some(info.title);
        }
        Ok(Err(err)) => {
            res.error_code = Some(classify_error(&err, url).into());
            res.detail = Some(diagnostic_message(&err, url).1);
        }
        Err(_) => {
            res.error_code = Some("NETWORK_TRANSIENT".into());
            res.detail = Some(format!(
                "Probe timed out after {}s",
                PROBE_TIMEOUT.as_secs()
            ));
        }
    }
    res.duration_ms = Some(started.elapsed().as_millis() as u64);
    res
}

pub async fn check_all_platforms(cookies: &CookiePreferences) -> Vec<PlatformHealthResult> {
    let futs = SAMPLES.iter().map(|(p, u)| probe_one(p, u, cookies));
    join_all(futs).await
}

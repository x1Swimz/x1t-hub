use crate::extractor::get_extractor_status;
use regex::Regex;
use serde_json::{json, Value};
use std::sync::LazyLock;
use x1t_core::ud_types::PlatformHealthResult;

static SIGNED_QUERY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)([?&](?:token|sig|signature|expires|expire|x-amz-[^=]+|stp|_nc_[^=]+|oh|oe)=)[^&\s"']+"#)
        .expect("valid regex")
});
static SECRET_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(x-app-token|authorization|cookie)\b\s*[:=]\s*\S+").expect("valid regex")
});

pub fn redact(value: &str) -> String {
    let step1 = SIGNED_QUERY_RE.replace_all(value, "${1}REDACTED");
    let step2 = SECRET_HEADER_RE.replace_all(&step1, "${1}=REDACTED");
    let mut out = step2.into_owned();
    if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
        let h = home.to_string_lossy();
        if !h.is_empty() && h.as_ref() != "~" {
            out = out.replace(h.as_ref(), "%USERPROFILE%");
        }
    }
    out
}

pub async fn collect_diagnostics(app_version: &str, last_health: &[PlatformHealthResult]) -> Value {
    let extractor = get_extractor_status().await;
    let last_error = last_health.iter().find_map(|r| r.error_code.clone());
    let platform_health: Vec<Value> = last_health
        .iter()
        .map(|item| {
            json!({
                "platform": item.platform,
                "ok": item.ok,
                "error_code": item.error_code,
                "duration_ms": item.duration_ms,
            })
        })
        .collect();

    json!({
        "app_version": redact(app_version),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "runtime": "rust",
        "extractor": {
            "active_version": redact(&extractor.active_version),
            "source": redact(&extractor.source),
            "location": extractor.location.as_deref().map(redact),
        },
        "last_error_code": last_error,
        "platform_health": platform_health,
    })
}

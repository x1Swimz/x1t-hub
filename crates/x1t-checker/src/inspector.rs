use crate::cookies::load_cookies;
use crate::transport::{build_default_transport, HttpResponse, HttpTransport, RequestOptions};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{TimeZone, Utc};
use regex::Regex;
use ring::digest::{Context, SHA256};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::LazyLock;
use std::time::Duration;
use tracing::{debug, info};
use url::Url;
use uuid::Uuid;
use x1t_core::checker_types::{
    Author, CheckerResult, Health, Information, OriginalDimensions, Quality, Statistics, StreamInfo,
};
use x1t_core::countries::resolve_region;
use x1t_core::{Result, X1tError};

const MOBILE_HOST: &str = "api16-normal-c-useast1a.tiktokv.com";
const MOBILE_AID: &str = "1988";
const MOBILE_APP: &str = "musical_ly";
const MOBILE_VERSION: &str = "35.1.3";
const MOBILE_MANIFEST: &str = "2023501030";
const MOBILE_UA: &str = "com.zhiliaoapp.musically/2023501030 (Linux; U; Android 13; en_US; Pixel 7; Build/TD1A.220804.031; Cronet/58.0.2991.0)";

const MAX_REDIRECTS: usize = 6;
const WAF_MAX_ITERATIONS: u32 = 1_000_000;

static SCHEME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^https?://").expect("valid static regex"));
static VIDEO_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/(?:video|photo)/(\d+)").expect("valid static regex"));
static URL_KEY_BITRATE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"_(\d+)$").expect("valid static regex"));
static REHYDRATION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?si)<script[^>]+id=["']__UNIVERSAL_DATA_FOR_REHYDRATION__["'][^>]*>(.*?)</script>"#,
    )
    .expect("valid static regex")
});
static CLASS_ATTR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bclass=["']([^"']*)["']"#).expect("valid static regex"));

/// Options controlling TikTok inspection.
#[derive(Debug, Clone)]
pub struct InspectOptions {
    pub cookies_file: Option<PathBuf>,
    pub cookie_header: Option<String>,
    pub cookies: BTreeMap<String, String>,
    pub timeout_secs: f64,
    pub retries: u32,
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self {
            cookies_file: None,
            cookie_header: None,
            cookies: BTreeMap::new(),
            timeout_secs: 30.0,
            retries: 1,
        }
    }
}

fn is_tiktok_host(host: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    h == "tiktok.com" || h.ends_with(".tiktok.com")
}

fn is_short_link_host(host: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(
        h.as_str(),
        "vt.tiktok.com" | "vm.tiktok.com" | "www.vt.tiktok.com" | "www.vm.tiktok.com"
    )
}

fn extract_video_id(value: &str) -> Option<String> {
    VIDEO_ID_RE
        .captures(value)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
}

fn is_redirect_status(status: u16) -> bool {
    matches!(status, 301 | 302 | 303 | 307 | 308)
}

fn web_headers() -> BTreeMap<String, String> {
    let mut h = BTreeMap::new();
    h.insert("Accept-Language".into(), "en-US,en;q=0.9".into());
    h
}

/// Resolve TikTok short links (`vt.tiktok.com`, `vm.tiktok.com`, `/t/...`) and extract `(canonical_url, aweme_id)`.
pub async fn resolve_url_with_transport(
    transport: &dyn HttpTransport,
    url: &str,
    timeout: Duration,
    cookies: &BTreeMap<String, String>,
) -> Result<(String, String)> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err(X1tError::Usage("URL is empty.".into()));
    }
    let raw = if SCHEME_RE.is_match(trimmed) {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };

    let parsed = Url::parse(&raw).map_err(|e| X1tError::Usage(format!("Invalid URL: {e}")))?;
    let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
    if !is_tiktok_host(&host) {
        return Err(X1tError::Usage(
            "Only TikTok URLs are supported (tiktok.com, vt.tiktok.com, vm.tiktok.com).".into(),
        ));
    }

    if let Some(id) = extract_video_id(parsed.path()) {
        return Ok((raw, id));
    }

    let is_short = is_short_link_host(&host) || parsed.path().starts_with("/t/");
    if !is_short {
        return Err(X1tError::Usage(
            "This TikTok URL does not point to a video.".into(),
        ));
    }

    let mut current = raw;
    let mut jar = cookies.clone();
    for _ in 0..MAX_REDIRECTS {
        let cur_parsed = Url::parse(&current)
            .map_err(|e| X1tError::Usage(format!("Invalid redirect URL: {e}")))?;
        let cur_host = cur_parsed
            .host_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !is_tiktok_host(&cur_host) {
            return Err(X1tError::Usage(
                "TikTok redirected to a non-TikTok host.".into(),
            ));
        }
        if let Some(id) = extract_video_id(cur_parsed.path()) {
            return Ok((current, id));
        }

        let opts = RequestOptions {
            headers: web_headers(),
            cookies: jar.clone(),
            follow_redirects: false,
            timeout,
        };
        let resp = transport.get_text(&current, &opts).await?;
        jar.extend(resp.set_cookies.clone());

        if is_redirect_status(resp.status) {
            let location = resp.headers.get("location").ok_or_else(|| {
                X1tError::Usage("TikTok returned a redirect without a location.".into())
            })?;
            current = cur_parsed
                .join(location)
                .map_err(|e| X1tError::Usage(format!("Invalid redirect location: {e}")))?
                .to_string();
            continue;
        }
        if resp.status == 429 {
            return Err(X1tError::Blocked(
                "TikTok rate-limited the short-link request (429). Try again later.".into(),
            ));
        }
        if resp.status >= 400 {
            return Err(X1tError::Unavailable(format!(
                "TikTok returned HTTP {} for this link.",
                resp.status
            )));
        }
        if Url::parse(&resp.url)
            .ok()
            .is_some_and(|u| u.path() == "/login")
        {
            return Err(X1tError::Unavailable(
                "TikTok requires login for this video.".into(),
            ));
        }
        let prefix: String = resp.body.chars().take(250_000).collect();
        if let Some(id) = extract_video_id(&prefix) {
            return Ok((resp.url, id));
        }
        return Err(X1tError::Usage(
            "This short link does not resolve to a TikTok video.".into(),
        ));
    }

    Err(X1tError::Usage("Too many TikTok redirects.".into()))
}

fn tag_class_by_id(html: &str, element_id: &str) -> Option<String> {
    let escaped = regex::escape(element_id);
    let pattern = format!(r#"(?i)<[^>]*\bid=["']{escaped}["'][^>]*>"#);
    let tag_re = Regex::new(&pattern).ok()?;
    let tag_match = tag_re.find(html)?;
    let class_val = CLASS_ATTR_RE
        .captures(tag_match.as_str())
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    Some(class_val)
}

fn decode_base64_lenient(raw: &str) -> Result<Vec<u8>> {
    let cleaned: String = raw.chars().filter(|c| !c.is_whitespace()).collect();
    let padded_len = (4 - (cleaned.len() % 4)) % 4;
    let mut padded = cleaned;
    for _ in 0..padded_len {
        padded.push('=');
    }
    STANDARD
        .decode(padded.as_bytes())
        .map_err(|_| X1tError::Blocked("Could not parse TikTok's WAF challenge.".into()))
}

/// Solve TikTok's Slardar proof-of-work WAF challenge and return challenge cookies.
pub fn solve_waf_challenge(html: &str) -> Result<BTreeMap<String, String>> {
    let encoded = tag_class_by_id(html, "cs")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            X1tError::Blocked("TikTok blocked the request with an unsupported challenge.".into())
        })?;

    let challenge_bytes = decode_base64_lenient(&encoded)?;
    let mut challenge: Value = serde_json::from_slice(&challenge_bytes)
        .map_err(|_| X1tError::Blocked("Could not parse TikTok's WAF challenge.".into()))?;

    let a_b64 = challenge
        .pointer("/v/a")
        .and_then(Value::as_str)
        .ok_or_else(|| X1tError::Blocked("Could not parse TikTok's WAF challenge.".into()))?
        .to_string();
    let c_b64 = challenge
        .pointer("/v/c")
        .and_then(Value::as_str)
        .ok_or_else(|| X1tError::Blocked("Could not parse TikTok's WAF challenge.".into()))?
        .to_string();

    let base_hash = decode_base64_lenient(&a_b64)?;
    let expected = decode_base64_lenient(&c_b64)?;

    let mut base_ctx = Context::new(&SHA256);
    base_ctx.update(&base_hash);

    let mut solution: Option<u32> = None;
    for number in 0..WAF_MAX_ITERATIONS {
        let mut ctx = base_ctx.clone();
        let candidate = number.to_string();
        ctx.update(candidate.as_bytes());
        let digest = ctx.finish();
        if digest.as_ref() == expected.as_slice() {
            solution = Some(number);
            break;
        }
    }

    let sol = solution
        .ok_or_else(|| X1tError::Blocked("Could not solve TikTok's WAF challenge.".into()))?;

    let sol_b64 = STANDARD.encode(sol.to_string().as_bytes());
    if let Some(obj) = challenge.as_object_mut() {
        obj.insert("d".into(), Value::String(sol_b64));
    }

    let cookie_name = tag_class_by_id(html, "wci")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "_wafchallengeid".into());
    let serialized = serde_json::to_string(&challenge)
        .map_err(|_| X1tError::Blocked("Could not serialize TikTok WAF solution.".into()))?;
    let cookie_value = STANDARD.encode(serialized.as_bytes());

    let mut cookies = BTreeMap::new();
    cookies.insert(cookie_name, cookie_value);
    if let (Some(rci), Some(rs)) = (tag_class_by_id(html, "rci"), tag_class_by_id(html, "rs")) {
        if !rci.is_empty() && !rs.is_empty() {
            cookies.insert(rci, rs);
        }
    }
    Ok(cookies)
}

/// Extract `webapp.video-detail.itemInfo.itemStruct` from `__UNIVERSAL_DATA_FOR_REHYDRATION__`.
pub fn extract_item_from_html(html: &str) -> Result<Value> {
    let cap = REHYDRATION_RE
        .captures(html)
        .and_then(|c| c.get(1))
        .ok_or_else(|| X1tError::Parse("TikTok page did not contain hydration data.".into()))?;

    let payload: Value = serde_json::from_str(cap.as_str())
        .map_err(|_| X1tError::Parse("TikTok hydration data was not valid JSON.".into()))?;

    let detail = payload
        .get("__DEFAULT_SCOPE__")
        .and_then(|s| s.get("webapp.video-detail"))
        .and_then(Value::as_object);

    if let Some(detail_obj) = detail {
        if let Some(status) = detail_obj.get("statusCode").filter(|v| !v.is_null()) {
            let status_str = match status {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                other => other.to_string(),
            };
            if status_str != "0" {
                let message = detail_obj
                    .get("statusMsg")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("TikTok status {status_str}"));
                if matches!(status_str.as_str(), "10204" | "10216") {
                    return Err(X1tError::Unavailable(message));
                }
                return Err(X1tError::Parse(message));
            }
        }
        if let Some(item) = detail_obj
            .get("itemInfo")
            .and_then(|i| i.get("itemStruct"))
            .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
        {
            return Ok(item.clone());
        }
    }

    Err(X1tError::Parse(
        "TikTok page had no itemStruct for this video.".into(),
    ))
}

async fn get_tiktok_page(
    transport: &dyn HttpTransport,
    url: &str,
    headers: &BTreeMap<String, String>,
    cookies: &mut BTreeMap<String, String>,
    timeout: Duration,
) -> Result<HttpResponse> {
    let mut current = url.to_string();
    for _ in 0..MAX_REDIRECTS {
        let parsed = Url::parse(&current)
            .map_err(|e| X1tError::Usage(format!("Invalid TikTok URL: {e}")))?;
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if !is_tiktok_host(&host) {
            return Err(X1tError::Usage(
                "TikTok redirected to a non-TikTok host.".into(),
            ));
        }
        let opts = RequestOptions {
            headers: headers.clone(),
            cookies: cookies.clone(),
            follow_redirects: false,
            timeout,
        };
        let resp = transport.get_text(&current, &opts).await?;
        cookies.extend(resp.set_cookies.clone());
        if is_redirect_status(resp.status) {
            let location = resp.headers.get("location").ok_or_else(|| {
                X1tError::Blocked("TikTok returned a redirect without a location.".into())
            })?;
            current = parsed
                .join(location)
                .map_err(|e| X1tError::Blocked(format!("Invalid redirect location: {e}")))?
                .to_string();
            continue;
        }
        return Ok(resp);
    }
    Err(X1tError::Blocked("Too many TikTok redirects.".into()))
}

pub(crate) async fn fetch_web_item(
    transport: &dyn HttpTransport,
    url: &str,
    timeout: Duration,
    cookies: &BTreeMap<String, String>,
    retries: u32,
) -> Result<Value> {
    let mut jar = cookies.clone();
    let headers = web_headers();
    let attempts = retries.saturating_add(1);
    let mut last_error: Option<X1tError> = None;

    for attempt in 0..attempts {
        let resp = match get_tiktok_page(transport, url, &headers, &mut jar, timeout).await {
            Ok(r) => r,
            Err(err) => {
                let msg = err.to_string();
                last_error = Some(err);
                if attempt + 1 < attempts {
                    tokio::time::sleep(Duration::from_secs(1 + u64::from(attempt))).await;
                    continue;
                }
                return Err(X1tError::Blocked(format!("Could not reach TikTok: {msg}")));
            }
        };

        let html = &resp.body;
        if html.contains("__UNIVERSAL_DATA_FOR_REHYDRATION__") {
            return extract_item_from_html(html);
        }

        if html.contains("id=\"cs\"")
            || html.contains("SlardarWAF")
            || html.contains("Please wait...")
        {
            let solved = solve_waf_challenge(html)?;
            jar.extend(solved);
            info!("Solved TikTok WAF challenge; retrying.");
            if attempt + 1 < attempts {
                continue;
            }
            return Err(X1tError::Blocked(
                "TikTok WAF challenge was solved but the page was still blocked.".into(),
            ));
        }

        if resp.status == 429 {
            return Err(X1tError::Blocked(
                "TikTok rate-limited the request (429). Try again later.".into(),
            ));
        }
        if resp.status == 404 {
            return Err(X1tError::Unavailable("Video not found (HTTP 404).".into()));
        }
        if resp.status >= 400 {
            return Err(X1tError::Unavailable(format!(
                "TikTok returned HTTP {}.",
                resp.status
            )));
        }
        if Url::parse(&resp.url)
            .ok()
            .is_some_and(|u| u.path() == "/login")
        {
            return Err(X1tError::Unavailable(
                "TikTok requires login for this video.".into(),
            ));
        }
        if html.to_ascii_lowercase().contains("captcha") {
            return Err(X1tError::Blocked(
                "TikTok served a captcha. Try again later or provide cookies.".into(),
            ));
        }

        last_error = Some(X1tError::Parse(
            "Could not find TikTok hydration data in the page.".into(),
        ));
    }

    Err(last_error
        .unwrap_or_else(|| X1tError::Blocked("TikTok did not return a usable page.".into())))
}

fn random_hex(len: usize) -> String {
    let mut out = String::with_capacity(len);
    while out.len() < len {
        let u = Uuid::new_v4();
        for b in u.as_bytes() {
            out.push_str(&format!("{b:02x}"));
            if out.len() >= len {
                break;
            }
        }
    }
    out
}

fn random_digits(len: usize) -> String {
    let mut out = String::with_capacity(len);
    while out.len() < len {
        for b in Uuid::new_v4().as_bytes() {
            out.push((b'0' + (b % 10)) as char);
            if out.len() >= len {
                break;
            }
        }
    }
    out
}

fn random_device_id() -> u64 {
    let bytes = *Uuid::new_v4().as_bytes();
    let val = u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);
    let min: u64 = 7_250_000_000_000_000_000;
    let max: u64 = 7_325_099_899_999_994_577;
    min + (val % (max - min + 1))
}

pub(crate) fn mobile_query(region: &str) -> Vec<(String, String)> {
    let now = Utc::now().timestamp();
    let reg = if region.trim().is_empty() {
        "US".to_string()
    } else {
        region.trim().to_ascii_uppercase()
    };
    let (tz_name, tz_offset, mcc_mnc) = if reg == "TH" {
        ("Asia/Bangkok", "25200", "52003")
    } else {
        ("America/New_York", "-14400", "310260")
    };

    vec![
        ("device_platform".into(), "android".into()),
        ("os".into(), "android".into()),
        ("ssmix".into(), "a".into()),
        ("_rticket".into(), (now * 1000).to_string()),
        ("cdid".into(), Uuid::new_v4().to_string()),
        ("channel".into(), "googleplay".into()),
        ("language".into(), "en".into()),
        ("os_api".into(), "29".into()),
        ("ac".into(), "wifi".into()),
        ("is_pad".into(), "0".into()),
        ("current_region".into(), reg.clone()),
        ("app_type".into(), "normal".into()),
        ("sys_region".into(), reg.clone()),
        ("last_install_time".into(), (now - 100_000).to_string()),
        ("timezone_name".into(), tz_name.into()),
        ("residence".into(), reg.clone()),
        ("app_language".into(), "en".into()),
        ("timezone_offset".into(), tz_offset.into()),
        ("host_abi".into(), "armeabi-v7a".into()),
        ("locale".into(), "en".into()),
        ("ac2".into(), "wifi5g".into()),
        ("uoo".into(), "1".into()),
        ("carrier_region".into(), reg.clone()),
        ("op_region".into(), reg.clone()),
        ("region".into(), reg),
        ("ts".into(), now.to_string()),
        ("device_id".into(), random_device_id().to_string()),
        ("iid".into(), random_device_id().to_string()),
        ("openudid".into(), random_hex(16)),
        ("uuid".into(), random_digits(16)),
        ("mcc_mnc".into(), mcc_mnc.into()),
        ("as".into(), "a1qwert123".into()),
        ("cp".into(), "cbfhckdckkde1".into()),
        ("is_my_cn".into(), "0".into()),
        ("aid".into(), MOBILE_AID.into()),
        ("app_name".into(), MOBILE_APP.into()),
        ("version_code".into(), "350103".into()),
        ("version_name".into(), MOBILE_VERSION.into()),
        ("manifest_version_code".into(), MOBILE_MANIFEST.into()),
        ("update_version_code".into(), MOBILE_MANIFEST.into()),
        ("ab_version".into(), MOBILE_VERSION.into()),
        ("build_number".into(), MOBILE_VERSION.into()),
        ("device_type".into(), "Pixel 7".into()),
        ("device_brand".into(), "Google".into()),
        ("os_version".into(), "13".into()),
        ("resolution".into(), "1080*2400".into()),
        ("dpi".into(), "420".into()),
    ]
}

pub(crate) async fn fetch_mobile_item(
    transport: &dyn HttpTransport,
    aweme_id: &str,
    region: &str,
    timeout: Duration,
    cookies: &BTreeMap<String, String>,
) -> Result<Value> {
    let mut url = Url::parse(&format!(
        "https://{MOBILE_HOST}/aweme/v1/multi/aweme/detail/"
    ))
    .map_err(|e| X1tError::Usage(format!("Invalid mobile endpoint URL: {e}")))?;
    {
        let mut qp = url.query_pairs_mut();
        for (k, v) in mobile_query(region) {
            qp.append_pair(&k, &v);
        }
    }

    let mut req_cookies = cookies.clone();
    req_cookies
        .entry("odin_tt".into())
        .or_insert_with(|| random_hex(160));

    let mut headers = BTreeMap::new();
    headers.insert("User-Agent".into(), MOBILE_UA.into());
    headers.insert("Accept".into(), "application/json".into());
    headers.insert("X-Argus".into(), String::new());

    let opts = RequestOptions {
        headers,
        cookies: req_cookies,
        follow_redirects: true,
        timeout,
    };
    let form = vec![
        ("aweme_ids".into(), format!("[{aweme_id}]")),
        ("request_source".into(), "0".into()),
    ];

    let resp = transport
        .post_form(url.as_str(), &form, &opts)
        .await
        .map_err(|e| X1tError::Blocked(format!("TikTok mobile API request failed: {e}")))?;

    if resp.status == 429 {
        return Err(X1tError::Blocked(
            "TikTok mobile API rate-limited the request (429). Try again later.".into(),
        ));
    }
    if resp.status != 200 {
        return Err(X1tError::Blocked(format!(
            "TikTok mobile API returned HTTP {}.",
            resp.status
        )));
    }
    if resp.body.is_empty() {
        return Err(X1tError::Blocked(
            "TikTok mobile API returned an empty response.".into(),
        ));
    }

    let payload: Value = serde_json::from_str(&resp.body)
        .map_err(|_| X1tError::Parse("TikTok mobile API returned invalid JSON.".into()))?;

    let details = payload
        .get("aweme_details")
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty());

    let Some(details) = details else {
        let message = payload
            .get("status_msg")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("TikTok mobile API returned no video details.");
        return Err(X1tError::Unavailable(message.into()));
    };

    let item = details[0].clone();
    if !item.is_object() {
        return Err(X1tError::Parse(
            "TikTok mobile API returned an unexpected video payload.".into(),
        ));
    }
    Ok(item)
}

fn to_u64(value: Option<&Value>) -> Option<u64> {
    let v = value?;
    match v {
        Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_i64().and_then(|i| u64::try_from(i).ok())),
        Value::String(s) => s.replace(',', "").trim().parse::<u64>().ok(),
        Value::Bool(b) => Some(u64::from(*b)),
        _ => None,
    }
}

fn to_u32(value: Option<&Value>) -> Option<u32> {
    to_u64(value).and_then(|n| u32::try_from(n).ok())
}

fn to_f64(value: Option<&Value>) -> Option<f64> {
    let v = value?;
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.replace(',', "").trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn first_val<'a>(obj: Option<&'a Map<String, Value>>, keys: &[&str]) -> Option<&'a Value> {
    let map = obj?;
    for k in keys {
        if let Some(v) = map.get(*k).filter(|v| !v.is_null()) {
            return Some(v);
        }
    }
    None
}

fn value_as_str(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

fn value_is_truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => {
            n.as_i64().is_some_and(|i| i != 0) || n.as_f64().is_some_and(|f| f != 0.0)
        }
        Some(Value::String(s)) => !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false"),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        _ => false,
    }
}

fn detect_codec(value: Option<&Value>, default: &str) -> String {
    let text = value_as_str(value).to_ascii_lowercase();
    if text.is_empty() {
        return default.to_string();
    }
    if text.contains("h264") || text.contains("avc") || text == "0" || text == "false" {
        return "h264".into();
    }
    if text.contains("h265")
        || text.contains("hevc")
        || text.contains("bytevc1")
        || text == "1"
        || text == "true"
    {
        return "hevc".into();
    }
    if text.contains("bytevc2") || text.contains("vvc") || text.contains("h266") {
        return "vvc".into();
    }
    default.to_string()
}

fn bitrate_from_url_key(url_key: Option<&str>) -> Option<u64> {
    let key = url_key?;
    URL_KEY_BITRATE_RE
        .captures(key)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<u64>().ok())
}

fn round_decimals(value: f64, places: i32) -> f64 {
    let factor = 10_f64.powi(places);
    (value * factor).round() / factor
}

fn short_side(width: u32, height: u32) -> u32 {
    if width > 0 && height > 0 {
        width.min(height)
    } else if height > 0 {
        height
    } else {
        width
    }
}

struct RawStreamFields<'a> {
    gear_name: String,
    codec: String,
    width: u32,
    height: u32,
    fps: Option<u32>,
    bitrate_bps: Option<u64>,
    size_bytes: Option<u64>,
    url_key: Option<String>,
    urls: Vec<String>,
    source: &'a str,
}

fn make_stream(raw: RawStreamFields<'_>) -> StreamInfo {
    let ss = short_side(raw.width, raw.height);
    let resolution = if ss == 0 {
        "unknown".into()
    } else if let Some(f) = raw.fps {
        format!("{ss}p{f}")
    } else {
        format!("{ss}p")
    };
    let bitrate_mbps = raw
        .bitrate_bps
        .filter(|&b| b > 0)
        .map(|b| round_decimals(b as f64 / 1_000_000.0, 3));
    let bitrate_mb_per_s = raw
        .bitrate_bps
        .filter(|&b| b > 0)
        .map(|b| round_decimals(b as f64 / 8.0 / 1_000_000.0, 3));
    let size_mb = raw
        .size_bytes
        .filter(|&s| s > 0)
        .map(|s| round_decimals(s as f64 / 1_000_000.0, 2));
    let is_browser_compatible = raw.codec == "h264";

    StreamInfo {
        gear_name: raw.gear_name,
        codec: raw.codec,
        width: raw.width,
        height: raw.height,
        fps: raw.fps,
        resolution,
        bitrate_bps: raw.bitrate_bps.filter(|&b| b > 0),
        bitrate_mbps,
        bitrate_mb_per_s,
        size_bytes: raw.size_bytes.filter(|&s| s > 0),
        size_mb,
        url_key: raw.url_key,
        source: raw.source.to_string(),
        is_browser_compatible,
        urls: Some(raw.urls),
    }
}

fn stream_from_mobile(
    address: &Map<String, Value>,
    entry: Option<&Map<String, Value>>,
    source: &str,
    default_codec: &str,
) -> StreamInfo {
    let url_key = address
        .get("url_key")
        .and_then(Value::as_str)
        .map(str::to_string);
    let bitrate = entry
        .and_then(|e| to_u64(e.get("bit_rate")))
        .filter(|&b| b > 0)
        .or_else(|| bitrate_from_url_key(url_key.as_deref()));
    let codec = detect_codec(entry.and_then(|e| e.get("is_bytevc1")), default_codec);
    let gear_name = entry
        .and_then(|e| e.get("gear_name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(source)
        .to_string();
    let urls = address
        .get("url_list")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    make_stream(RawStreamFields {
        gear_name,
        codec,
        width: to_u32(address.get("width")).unwrap_or(0),
        height: to_u32(address.get("height")).unwrap_or(0),
        fps: entry.and_then(|e| to_u32(e.get("fps"))).filter(|&f| f > 0),
        bitrate_bps: bitrate,
        size_bytes: to_u64(address.get("data_size")).filter(|&s| s > 0),
        url_key,
        urls,
        source,
    })
}

fn stream_from_web(
    address: &Map<String, Value>,
    entry: Option<&Map<String, Value>>,
    source: &str,
) -> StreamInfo {
    let url_key = address
        .get("UrlKey")
        .and_then(Value::as_str)
        .map(str::to_string);
    let bitrate = entry
        .and_then(|e| to_u64(e.get("Bitrate")))
        .filter(|&b| b > 0)
        .or_else(|| bitrate_from_url_key(url_key.as_deref()));
    let codec = detect_codec(entry.and_then(|e| e.get("CodecType")), "h264");
    let gear_name = entry
        .and_then(|e| e.get("GearName"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(source)
        .to_string();
    let fps = entry
        .and_then(|e| first_val(Some(e), &["BitrateFPS", "FPS"]))
        .and_then(|v| to_u32(Some(v)))
        .filter(|&f| f > 0);
    let urls = address
        .get("UrlList")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    make_stream(RawStreamFields {
        gear_name,
        codec,
        width: to_u32(address.get("Width")).unwrap_or(0),
        height: to_u32(address.get("Height")).unwrap_or(0),
        fps,
        bitrate_bps: bitrate,
        size_bytes: to_u64(address.get("DataSize")).filter(|&s| s > 0),
        url_key,
        urls,
        source,
    })
}

fn matching_mobile_entry<'a>(
    address: &Map<String, Value>,
    bitrates: &[&'a Map<String, Value>],
) -> Option<&'a Map<String, Value>> {
    let url_key = address.get("url_key").and_then(Value::as_str);
    if let Some(key) = url_key {
        for entry in bitrates {
            if entry
                .get("play_addr")
                .and_then(Value::as_object)
                .and_then(|a| a.get("url_key"))
                .and_then(Value::as_str)
                == Some(key)
            {
                return Some(entry);
            }
        }
    }
    let width = to_u32(address.get("width")).unwrap_or(0);
    let height = to_u32(address.get("height")).unwrap_or(0);
    for entry in bitrates {
        if let Some(a) = entry.get("play_addr").and_then(Value::as_object) {
            if to_u32(a.get("width")).unwrap_or(0) == width
                && to_u32(a.get("height")).unwrap_or(0) == height
            {
                return Some(entry);
            }
        }
    }
    None
}

fn matching_web_entry<'a>(
    address: &Map<String, Value>,
    bitrates: &[&'a Map<String, Value>],
) -> Option<&'a Map<String, Value>> {
    let url_key = address.get("UrlKey").and_then(Value::as_str);
    if let Some(key) = url_key {
        for entry in bitrates {
            if entry
                .get("PlayAddr")
                .and_then(Value::as_object)
                .and_then(|a| a.get("UrlKey"))
                .and_then(Value::as_str)
                == Some(key)
            {
                return Some(entry);
            }
        }
    }
    let width = to_u32(address.get("Width")).unwrap_or(0);
    let height = to_u32(address.get("Height")).unwrap_or(0);
    for entry in bitrates {
        if let Some(a) = entry.get("PlayAddr").and_then(Value::as_object) {
            if to_u32(a.get("Width")).unwrap_or(0) == width
                && to_u32(a.get("Height")).unwrap_or(0) == height
            {
                return Some(entry);
            }
        }
    }
    None
}

fn stream_dedup_key(s: &StreamInfo) -> String {
    s.url_key
        .clone()
        .filter(|k| !k.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}x{}:{}",
                s.width,
                s.height,
                s.bitrate_bps
                    .map(|b| b.to_string())
                    .unwrap_or_else(|| "None".into())
            )
        })
}

fn build_quality(
    web_video: Option<&Map<String, Value>>,
    mobile_video: Option<&Map<String, Value>>,
) -> Quality {
    let mobile_bitrates: Vec<&Map<String, Value>> = mobile_video
        .and_then(|v| v.get("bit_rate"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();

    let web_bitrates: Vec<&Map<String, Value>> = web_video
        .and_then(|v| v.get("bitrateInfo"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default();

    let mut browser: Option<StreamInfo> = None;
    if let Some(mobile_play) = mobile_video
        .and_then(|v| v.get("play_addr"))
        .and_then(Value::as_object)
        .filter(|a| {
            a.get("url_key")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
    {
        let entry = matching_mobile_entry(mobile_play, &mobile_bitrates);
        browser = Some(stream_from_mobile(mobile_play, entry, "browser", "h264"));
    }
    if browser.is_none() {
        if let Some(web_play) = web_video
            .and_then(|v| v.get("PlayAddrStruct"))
            .and_then(Value::as_object)
            .filter(|a| {
                a.get("UrlKey")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            })
        {
            let entry = matching_web_entry(web_play, &web_bitrates);
            browser = Some(stream_from_web(web_play, entry, "browser"));
        }
    }
    if browser.is_none() {
        let codec = detect_codec(web_video.and_then(|v| v.get("codecType")), "h264");
        let bitrate = web_video
            .and_then(|v| to_u64(v.get("bitrate")))
            .filter(|&b| b > 0);
        let size = web_video
            .and_then(|v| to_u64(v.get("size")))
            .filter(|&s| s > 0);
        browser = Some(make_stream(RawStreamFields {
            gear_name: "play_addr".into(),
            codec,
            width: web_video.and_then(|v| to_u32(v.get("width"))).unwrap_or(0),
            height: web_video.and_then(|v| to_u32(v.get("height"))).unwrap_or(0),
            fps: None,
            bitrate_bps: bitrate,
            size_bytes: size,
            url_key: None,
            urls: Vec::new(),
            source: "browser",
        }));
    }

    let browser_url_key = browser.as_ref().and_then(|b| b.url_key.as_deref());

    let mut phone: Option<StreamInfo> = None;
    let mut h264_entries: Vec<&Map<String, Value>> = mobile_bitrates
        .iter()
        .copied()
        .filter(|entry| {
            detect_codec(entry.get("is_bytevc1"), "h264") == "h264"
                && entry
                    .get("play_addr")
                    .and_then(Value::as_object)
                    .and_then(|a| a.get("url_key"))
                    .and_then(Value::as_str)
                    != browser_url_key
        })
        .collect();
    h264_entries.sort_by(|a, b| {
        let ah = a
            .get("play_addr")
            .and_then(Value::as_object)
            .and_then(|p| to_u32(p.get("height")))
            .unwrap_or(0);
        let bh = b
            .get("play_addr")
            .and_then(Value::as_object)
            .and_then(|p| to_u32(p.get("height")))
            .unwrap_or(0);
        let ab = to_u64(a.get("bit_rate")).unwrap_or(0);
        let bb = to_u64(b.get("bit_rate")).unwrap_or(0);
        (bh, bb).cmp(&(ah, ab))
    });

    if let Some(entry) = h264_entries.first() {
        if let Some(addr) = entry.get("play_addr").and_then(Value::as_object) {
            phone = Some(stream_from_mobile(addr, Some(entry), "phone", "h264"));
        }
    } else if let Some(download) = mobile_video
        .and_then(|v| v.get("download_addr"))
        .and_then(Value::as_object)
    {
        let dl_key = download
            .get("url_key")
            .and_then(Value::as_str)
            .unwrap_or("");
        if Some(dl_key) != browser_url_key {
            phone = Some(stream_from_mobile(download, None, "download", "h264"));
        }
    }

    if phone.is_none() {
        let web_entry_short = |entry: &Map<String, Value>| -> u32 {
            let addr = entry.get("PlayAddr").and_then(Value::as_object);
            let w = addr.and_then(|a| to_u32(a.get("Width"))).unwrap_or(0);
            let h = addr.and_then(|a| to_u32(a.get("Height"))).unwrap_or(0);
            if w > 0 && h > 0 {
                w.min(h)
            } else {
                w.max(h)
            }
        };
        let mut web_h264: Vec<&Map<String, Value>> = web_bitrates
            .iter()
            .copied()
            .filter(|entry| {
                detect_codec(entry.get("CodecType"), "h264") == "h264"
                    && entry
                        .get("PlayAddr")
                        .and_then(Value::as_object)
                        .and_then(|a| a.get("UrlKey"))
                        .and_then(Value::as_str)
                        != browser_url_key
            })
            .collect();
        web_h264.sort_by(|a, b| {
            let as_ = web_entry_short(a);
            let bs_ = web_entry_short(b);
            let ab = to_u64(a.get("Bitrate")).unwrap_or(0);
            let bb = to_u64(b.get("Bitrate")).unwrap_or(0);
            (bs_, bb).cmp(&(as_, ab))
        });
        if let Some(entry) = web_h264.first() {
            if let Some(addr) = entry.get("PlayAddr").and_then(Value::as_object) {
                phone = Some(stream_from_web(addr, Some(entry), "phone"));
            }
        }
    }

    let mut hevc_streams: Vec<StreamInfo> = Vec::new();
    let mut seen_hevc = BTreeSet::new();
    let mut push_hevc = |stream: StreamInfo| {
        if seen_hevc.insert(stream_dedup_key(&stream)) {
            hevc_streams.push(stream);
        }
    };

    for entry in &mobile_bitrates {
        let c = detect_codec(entry.get("is_bytevc1"), "h264");
        if matches!(c.as_str(), "hevc" | "vvc") {
            if let Some(addr) = entry.get("play_addr").and_then(Value::as_object) {
                push_hevc(stream_from_mobile(addr, Some(entry), "hevc", "h264"));
            }
        }
    }
    if let Some(mobile_hevc) = mobile_video
        .and_then(|v| v.get("play_addr_bytevc1"))
        .and_then(Value::as_object)
        .filter(|a| {
            a.get("url_key")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        })
    {
        let hevc_entries: Vec<&Map<String, Value>> = mobile_bitrates
            .iter()
            .copied()
            .filter(|e| {
                matches!(
                    detect_codec(e.get("is_bytevc1"), "h264").as_str(),
                    "hevc" | "vvc"
                )
            })
            .collect();
        let matched = matching_mobile_entry(mobile_hevc, &hevc_entries);
        push_hevc(stream_from_mobile(mobile_hevc, matched, "hevc", "hevc"));
    }
    for entry in &web_bitrates {
        let c = detect_codec(entry.get("CodecType"), "h264");
        if matches!(c.as_str(), "hevc" | "vvc") {
            if let Some(addr) = entry.get("PlayAddr").and_then(Value::as_object) {
                push_hevc(stream_from_web(addr, Some(entry), "hevc"));
            }
        }
    }
    hevc_streams.sort_by(|a, b| {
        (short_side(b.width, b.height), b.bitrate_bps.unwrap_or(0))
            .cmp(&(short_side(a.width, a.height), a.bitrate_bps.unwrap_or(0)))
    });

    let mut tiers: Vec<StreamInfo> = Vec::new();
    let mut seen_tiers = BTreeSet::new();
    let mut push_tier = |stream: Option<StreamInfo>| {
        if let Some(s) = stream {
            if seen_tiers.insert(stream_dedup_key(&s)) {
                tiers.push(s);
            }
        }
    };
    push_tier(browser.clone());
    push_tier(phone.clone());
    for s in &hevc_streams {
        push_tier(Some(s.clone()));
    }
    for entry in &mobile_bitrates {
        if let Some(addr) = entry.get("play_addr").and_then(Value::as_object) {
            push_tier(Some(stream_from_mobile(addr, Some(entry), "tier", "h264")));
        }
    }
    for entry in &web_bitrates {
        if let Some(addr) = entry.get("PlayAddr").and_then(Value::as_object) {
            push_tier(Some(stream_from_web(addr, Some(entry), "tier")));
        }
    }
    tiers.sort_by(|a, b| {
        (short_side(b.width, b.height), b.bitrate_bps.unwrap_or(0))
            .cmp(&(short_side(a.width, a.height), a.bitrate_bps.unwrap_or(0)))
    });

    let orig_w = mobile_video
        .and_then(|v| to_u32(v.get("width")))
        .or_else(|| web_video.and_then(|v| to_u32(v.get("width"))))
        .unwrap_or(0);
    let orig_h = mobile_video
        .and_then(|v| to_u32(v.get("height")))
        .or_else(|| web_video.and_then(|v| to_u32(v.get("height"))))
        .unwrap_or(0);
    let original = OriginalDimensions {
        width: Some(orig_w),
        height: Some(orig_h),
    };

    let vq_score = web_video
        .and_then(|v| first_val(Some(v), &["VQScore", "vqScore"]))
        .and_then(|v| to_f64(Some(v)))
        .filter(|&v| v != 0.0);

    let mut notes = Vec::new();
    let orig_short = if orig_w > 0 && orig_h > 0 {
        orig_w.min(orig_h)
    } else {
        0
    };
    if let Some(best_hevc) = hevc_streams.first() {
        let best_short = short_side(best_hevc.width, best_hevc.height);
        if orig_short >= 1080 && best_short < orig_short {
            notes.push(
                "Best public HEVC tier is below the original resolution; the 1080p/60fps original may require authenticated creator data.".into(),
            );
        } else if browser
            .as_ref()
            .and_then(|b| b.fps)
            .is_some_and(|f| f >= 60)
            && best_hevc.fps.unwrap_or(0) < 60
        {
            notes.push(
                "Best public HEVC tier is below 60fps; the 60fps original may require authenticated creator data.".into(),
            );
        }
    } else {
        notes.push("No HEVC stream was exposed in public data.".into());
    }

    Quality {
        original,
        vq_score,
        browser,
        phone,
        play_addr_bytevc1: hevc_streams,
        tiers,
        notes,
    }
}

fn compute_health(quality: &Quality) -> Health {
    let mut score: i32 = 100;
    let mut issues = Vec::new();
    let orig_short = match (quality.original.width, quality.original.height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => w.min(h),
        _ => 0,
    };

    if let Some(best_hevc) = quality.play_addr_bytevc1.first() {
        let best_short = short_side(best_hevc.width, best_hevc.height);
        if orig_short >= 1080 && best_short < orig_short {
            score -= 15;
            issues.push("hevc_below_original".into());
        }
        if quality
            .browser
            .as_ref()
            .and_then(|b| b.fps)
            .is_some_and(|f| f >= 60)
            && best_hevc.fps.unwrap_or(0) < 60
        {
            score -= 10;
            issues.push("hevc_below_60fps".into());
        }
        if best_short >= 1080 && best_hevc.bitrate_mbps.is_some_and(|b| b < 1.0) {
            score -= 10;
            issues.push("low_hevc_bitrate".into());
        }
    } else {
        score -= 15;
        issues.push("no_hevc".into());
    }

    if let Some(vq) = quality.vq_score {
        if vq < 50.0 {
            score -= 20;
            issues.push("very_low_vq".into());
        } else if vq < 65.0 {
            score -= 10;
            issues.push("low_vq".into());
        }
    }

    let clamped = score.clamp(0, 100) as u32;
    let grade = if clamped >= 90 {
        "excellent"
    } else if clamped >= 75 {
        "good"
    } else if clamped >= 60 {
        "fair"
    } else {
        "poor"
    }
    .to_string();

    Health {
        score: clamped,
        grade,
        issues,
    }
}

fn duration_seconds(
    mobile_video: Option<&Map<String, Value>>,
    web_video: Option<&Map<String, Value>>,
) -> Option<u64> {
    if let Some(ms) = mobile_video.and_then(|v| to_u64(v.get("duration"))) {
        return Some(ms / 1000);
    }
    web_video.and_then(|v| to_u64(v.get("duration")))
}

fn source_from_video(
    mobile_video: Option<&Map<String, Value>>,
    web_video: Option<&Map<String, Value>>,
) -> String {
    let val = mobile_video
        .and_then(|v| v.get("is_bytevc1"))
        .filter(|v| !v.is_null())
        .or_else(|| {
            web_video
                .and_then(|v| v.get("isBytevc1"))
                .filter(|v| !v.is_null())
        });

    match val {
        Some(Value::Number(n)) if n.as_i64() == Some(0) => "Browser".into(),
        Some(Value::String(s)) if s == "0" => "Browser".into(),
        Some(Value::Bool(false)) => "Browser".into(),
        Some(Value::Number(n)) if matches!(n.as_i64(), Some(1 | 2)) => "Mobile".into(),
        Some(Value::String(s)) if s == "1" || s == "2" => "Mobile".into(),
        Some(Value::Bool(true)) => "Mobile".into(),
        _ => "Unknown".into(),
    }
}

fn restriction_status(
    web_item: Option<&Map<String, Value>>,
    mobile_item: Option<&Map<String, Value>>,
) -> (String, Vec<String>) {
    let mut reasons = Vec::new();
    let mut push_unique = |reason: &str| {
        if !reasons.iter().any(|r| r == reason) {
            reasons.push(reason.to_string());
        }
    };

    if let Some(status) = mobile_item
        .and_then(|m| m.get("status"))
        .and_then(Value::as_object)
    {
        if value_is_truthy(status.get("is_prohibited")) {
            push_unique("prohibited");
        }
        if value_is_truthy(status.get("in_reviewing")) {
            push_unique("under_review");
        }
        if value_is_truthy(status.get("private_status")) {
            push_unique("private");
        }
        if value_is_truthy(status.get("is_delete")) {
            push_unique("deleted");
        }
        if let Some(review) = status.get("review_result").and_then(Value::as_object) {
            if value_is_truthy(review.get("review_status")) {
                push_unique("review_restricted");
            }
        }
    }

    if let Some(web) = web_item {
        if value_is_truthy(web.get("isProhibited")) {
            push_unique("prohibited");
        }
        if value_is_truthy(web.get("isReviewing")) {
            push_unique("under_review");
        }
        if value_is_truthy(web.get("privateItem")) {
            push_unique("private");
        }
        if value_is_truthy(web.get("secret")) {
            push_unique("secret");
        }
        if value_is_truthy(web.get("forFriend")) {
            push_unique("friends_only");
        }
        if to_u64(web.get("takeDown")).unwrap_or(0) > 0 {
            push_unique("taken_down");
        }
        if value_is_truthy(web.get("warnInfo")) {
            push_unique("warning");
        }
    }

    if reasons.is_empty() {
        ("No".into(), reasons)
    } else if reasons.len() == 1 && reasons[0] == "under_review" {
        ("Under review".into(), reasons)
    } else {
        ("Yes".into(), reasons)
    }
}

fn extract_categories(
    web_item: Option<&Map<String, Value>>,
    mobile_item: Option<&Map<String, Value>>,
) -> Vec<String> {
    if let Some(labels) = web_item
        .and_then(|w| w.get("diversificationLabels"))
        .and_then(Value::as_array)
    {
        let out: Vec<String> = labels
            .iter()
            .filter(|v| value_is_truthy(Some(v)))
            .map(|v| value_as_str(Some(v)))
            .filter(|s| !s.is_empty())
            .collect();
        if !out.is_empty() {
            return out;
        }
    }

    if let Some(hybrid) = mobile_item
        .and_then(|m| m.get("hybrid_label"))
        .and_then(Value::as_array)
    {
        let mut out = Vec::new();
        for entry in hybrid {
            let text = if let Some(obj) = entry.as_object() {
                first_val(Some(obj), &["text", "label"]).map(|v| value_as_str(Some(v)))
            } else if value_is_truthy(Some(entry)) {
                Some(value_as_str(Some(entry)))
            } else {
                None
            };
            if let Some(t) = text.filter(|s| !s.is_empty()) {
                out.push(t);
            }
        }
        return out;
    }
    Vec::new()
}

fn music_url_from_map(music: Option<&Map<String, Value>>) -> String {
    let Some(val) = first_val(music, &["playUrl", "play_url"]) else {
        return String::new();
    };
    if let Some(obj) = val.as_object() {
        if let Some(arr) = first_val(Some(obj), &["url_list", "UrlList"]).and_then(Value::as_array)
        {
            for item in arr {
                if let Some(s) = item.as_str().filter(|s| !s.is_empty()) {
                    return s.to_string();
                }
            }
        }
        return String::new();
    }
    value_as_str(Some(val))
}

/// Merge web hydration `itemStruct` and mobile `aweme_details[0]` into a [`CheckerResult`].
pub fn build_result(
    web_item: Option<&Value>,
    mobile_item: Option<&Value>,
    url: &str,
    warnings: Vec<String>,
) -> CheckerResult {
    let web_obj = web_item.and_then(Value::as_object);
    let mobile_obj = mobile_item.and_then(Value::as_object);

    let web_video = web_obj
        .and_then(|w| w.get("video"))
        .and_then(Value::as_object);
    let mobile_video = mobile_obj
        .and_then(|m| m.get("video"))
        .and_then(Value::as_object);
    let web_stats = web_obj
        .and_then(|w| w.get("stats"))
        .and_then(Value::as_object);
    let web_stats_v2 = web_obj
        .and_then(|w| w.get("statsV2"))
        .and_then(Value::as_object);
    let mobile_stats = mobile_obj
        .and_then(|m| m.get("statistics"))
        .and_then(Value::as_object);

    let stat = |mobile_key: &str, web_key: &str| -> u64 {
        let raw = mobile_stats
            .and_then(|s| s.get(mobile_key))
            .filter(|v| !v.is_null())
            .or_else(|| {
                web_stats
                    .and_then(|s| s.get(web_key))
                    .filter(|v| !v.is_null())
            });
        to_u64(raw).unwrap_or(0)
    };

    let reposts_raw = mobile_stats
        .and_then(|s| s.get("repost_count"))
        .filter(|v| !v.is_null())
        .or_else(|| {
            web_stats_v2
                .and_then(|s| s.get("repostCount"))
                .filter(|v| !v.is_null())
        });

    let statistics = Statistics {
        views: stat("play_count", "playCount"),
        likes: stat("digg_count", "diggCount"),
        comments: stat("comment_count", "commentCount"),
        favorites: stat("collect_count", "collectCount"),
        shares: stat("share_count", "shareCount"),
        downloads: to_u64(mobile_stats.and_then(|s| s.get("download_count"))).unwrap_or(0),
        downloads_available: mobile_stats.is_some_and(|s| s.contains_key("download_count")),
        reposts: to_u64(reposts_raw).unwrap_or(0),
    };

    let web_author = web_obj
        .and_then(|w| w.get("author"))
        .and_then(Value::as_object);
    let mobile_author = mobile_obj
        .and_then(|m| m.get("author"))
        .and_then(Value::as_object);
    let web_author_stats = web_obj
        .and_then(|w| w.get("authorStats"))
        .and_then(Value::as_object);

    let nickname = mobile_author
        .and_then(|a| a.get("nickname"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            web_author
                .and_then(|a| a.get("nickname"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("Unknown")
        .to_string();

    let unique_id = mobile_author
        .and_then(|a| a.get("unique_id"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            web_author
                .and_then(|a| a.get("uniqueId"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("")
        .to_string();

    let verified = mobile_author
        .and_then(|a| a.get("verified"))
        .filter(|v| !v.is_null())
        .map(|v| value_is_truthy(Some(v)))
        .unwrap_or_else(|| value_is_truthy(web_author.and_then(|a| a.get("verified"))));

    let followers = web_author_stats
        .and_then(|s| to_u64(s.get("followerCount")))
        .filter(|&f| f > 0);

    let author = Author {
        nickname,
        unique_id,
        verified,
        followers,
    };

    let raw_region = mobile_obj
        .and_then(|m| m.get("region"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            web_obj
                .and_then(|w| w.get("locationCreated"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            web_author
                .and_then(|a| a.get("region"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        });
    let (region, region_name, region_flag) = resolve_region(raw_region);

    let (shadowban, restriction_reasons) = restriction_status(web_obj, mobile_obj);
    let created_raw = mobile_obj
        .and_then(|m| m.get("create_time"))
        .filter(|v| !v.is_null())
        .or_else(|| {
            web_obj
                .and_then(|w| w.get("createTime"))
                .filter(|v| !v.is_null())
        });
    let created_at = created_raw
        .and_then(|v| to_u64(Some(v)))
        .and_then(|ts| i64::try_from(ts).ok())
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
        .map(|dt| dt.to_rfc3339());

    let web_music = web_obj
        .and_then(|w| w.get("music"))
        .and_then(Value::as_object);
    let mobile_music = mobile_obj
        .and_then(|m| m.get("music"))
        .and_then(Value::as_object);
    let music = web_music.or(mobile_music);

    let id = mobile_obj
        .and_then(|m| m.get("aweme_id"))
        .map(|v| value_as_str(Some(v)))
        .filter(|s| !s.is_empty())
        .or_else(|| {
            web_obj
                .and_then(|w| w.get("id"))
                .map(|v| value_as_str(Some(v)))
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();

    let caption = mobile_obj
        .and_then(|m| m.get("desc"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| web_obj.and_then(|w| w.get("desc")).and_then(Value::as_str))
        .unwrap_or("")
        .to_string();

    let mut music_url = music_url_from_map(web_music);
    if music_url.is_empty() {
        music_url = music_url_from_map(mobile_music);
    }

    let information = Information {
        id: id.clone(),
        caption,
        created_at,
        author,
        region,
        region_name,
        region_flag,
        source: source_from_video(mobile_video, web_video),
        shadowban,
        restriction_reasons,
        music_title: music
            .and_then(|m| m.get("title"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        music_url,
        duration_seconds: duration_seconds(mobile_video, web_video),
    };

    let mut quality = build_quality(web_video, mobile_video);
    let health = compute_health(&quality);
    let categories = extract_categories(web_obj, mobile_obj);

    let mut all_warnings = warnings;
    if mobile_obj.is_none_or(|m| m.is_empty()) {
        all_warnings.push(
            "Mobile API data unavailable; downloads, original size and source may be incomplete."
                .into(),
        );
        quality
            .notes
            .push("Original dimensions may reflect the browser stream, not the upload.".into());
    }
    if quality.vq_score.is_none() {
        all_warnings.push("VQ score is missing or TikTok reported it as unscored.".into());
    }

    let mut meta = BTreeMap::new();
    meta.insert("url".into(), Value::String(url.to_string()));
    meta.insert("video_id".into(), Value::String(id));
    meta.insert(
        "web_ok".into(),
        Value::Bool(web_obj.is_some_and(|w| !w.is_empty())),
    );
    meta.insert(
        "mobile_ok".into(),
        Value::Bool(mobile_obj.is_some_and(|m| !m.is_empty())),
    );
    meta.insert(
        "shadowban_note".into(),
        Value::String("Public-signal heuristic; not an official TikTok verdict.".into()),
    );
    meta.insert("fetched_at".into(), Value::String(Utc::now().to_rfc3339()));

    CheckerResult {
        ok: true,
        meta,
        statistics,
        information,
        quality,
        health,
        categories,
        warnings: all_warnings,
    }
}

/// Remove `urls` from all streams in a [`CheckerResult`] (for `--include-urls=false`).
pub fn strip_urls(result: &mut CheckerResult) {
    if let Some(s) = result.quality.browser.as_mut() {
        s.urls = None;
    }
    if let Some(s) = result.quality.phone.as_mut() {
        s.urls = None;
    }
    for s in &mut result.quality.play_addr_bytevc1 {
        s.urls = None;
    }
    for s in &mut result.quality.tiers {
        s.urls = None;
    }
}

/// Inspect a TikTok URL using a caller-provided [`HttpTransport`].
pub async fn inspect_tiktok_with_transport(
    transport: &dyn HttpTransport,
    url: &str,
    opts: &InspectOptions,
) -> Result<CheckerResult> {
    let mut cookies = load_cookies(opts.cookies_file.as_deref(), opts.cookie_header.as_deref())?;
    cookies.extend(opts.cookies.clone());

    let secs = if opts.timeout_secs.is_finite() && opts.timeout_secs > 0.0 {
        opts.timeout_secs
    } else {
        30.0
    };
    let timeout = Duration::from_secs_f64(secs);

    let (canonical_url, video_id) =
        resolve_url_with_transport(transport, url, timeout, &cookies).await?;

    let mut warnings = Vec::new();
    let mut web_item: Option<Value> = None;
    let mut mobile_item: Option<Value> = None;
    let mut web_err: Option<X1tError> = None;
    let mut mobile_err: Option<X1tError> = None;

    match fetch_web_item(transport, &canonical_url, timeout, &cookies, opts.retries).await {
        Ok(item) => web_item = Some(item),
        Err(err) => {
            debug!("Web fetch failed: {err}");
            warnings.push(format!("Web page: {err}"));
            web_err = Some(err);
        }
    }

    let region = web_item
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|w| {
            w.get("locationCreated")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    w.get("author")
                        .and_then(Value::as_object)
                        .and_then(|a| a.get("region"))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                })
        })
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_else(|| "US".into());

    match fetch_mobile_item(transport, &video_id, &region, timeout, &cookies).await {
        Ok(item) => mobile_item = Some(item),
        Err(err) => {
            debug!("Mobile fetch failed: {err}");
            warnings.push(format!("Mobile API: {err}"));
            mobile_err = Some(err);
        }
    }

    if web_item.is_none() && mobile_item.is_none() {
        let detail = if warnings.is_empty() {
            "TikTok returned no usable data.".into()
        } else {
            warnings.join(" | ")
        };
        let errs: Vec<&X1tError> = [web_err.as_ref(), mobile_err.as_ref()]
            .into_iter()
            .flatten()
            .collect();
        if !errs.is_empty()
            && errs
                .iter()
                .all(|e| matches!(e, X1tError::Blocked(_) | X1tError::Network(_)))
        {
            return Err(X1tError::Blocked(format!(
                "Could not inspect this TikTok video. {detail}"
            )));
        }
        return Err(X1tError::Unavailable(format!(
            "Could not inspect this TikTok video. {detail}"
        )));
    }

    Ok(build_result(
        web_item.as_ref(),
        mobile_item.as_ref(),
        &canonical_url,
        warnings,
    ))
}

/// Inspect a TikTok video/photo URL using the configured default [`HttpTransport`].
pub async fn inspect_tiktok(url: &str, opts: &InspectOptions) -> Result<CheckerResult> {
    let transport = build_default_transport()?;
    inspect_tiktok_with_transport(transport.as_ref(), url, opts).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::formatter::{format_json, format_text};
    use async_trait::async_trait;
    use serde_json::json;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MockTransport {
        responses: Arc<Mutex<Vec<HttpResponse>>>,
        requests: Arc<Mutex<Vec<(String, RequestOptions)>>>,
    }

    impl MockTransport {
        fn with_responses(responses: Vec<HttpResponse>) -> Self {
            Self {
                responses: Arc::new(Mutex::new(responses)),
                requests: Arc::new(Mutex::new(Vec::new())),
            }
        }
    }

    #[async_trait]
    impl HttpTransport for MockTransport {
        async fn get_text(&self, url: &str, opts: &RequestOptions) -> Result<HttpResponse> {
            self.requests
                .lock()
                .unwrap()
                .push((url.to_string(), opts.clone()));
            let mut q = self.responses.lock().unwrap();
            if q.is_empty() {
                return Err(X1tError::Network("no mock response".into()));
            }
            Ok(q.remove(0))
        }

        async fn post_form(
            &self,
            url: &str,
            _form: &[(String, String)],
            opts: &RequestOptions,
        ) -> Result<HttpResponse> {
            self.requests
                .lock()
                .unwrap()
                .push((url.to_string(), opts.clone()));
            let mut q = self.responses.lock().unwrap();
            if q.is_empty() {
                return Err(X1tError::Network("no mock response".into()));
            }
            Ok(q.remove(0))
        }

        async fn download_to_file(
            &self,
            _url: &str,
            _out_path: &Path,
            _opts: &RequestOptions,
        ) -> Result<u64> {
            Ok(0)
        }
    }

    fn web_hydration_html(item_struct: &Value) -> String {
        let doc = json!({
            "__DEFAULT_SCOPE__": {
                "webapp.video-detail": {
                    "statusCode": 0,
                    "itemInfo": {
                        "itemStruct": item_struct
                    }
                }
            }
        });
        format!(
            "<html><body><script id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\" type=\"application/json\">{}</script></body></html>",
            doc
        )
    }

    fn sample_web_item() -> Value {
        json!({
            "id": "7508048429776407830",
            "desc": "Test clip #fyp",
            "createTime": "1730000000",
            "locationCreated": "TH",
            "diversificationLabels": ["Gaming", "FPS"],
            "author": {
                "nickname": "Swimz",
                "uniqueId": "x1swimz",
                "verified": true,
                "region": "TH"
            },
            "authorStats": { "followerCount": 12500 },
            "stats": {
                "playCount": 50000,
                "diggCount": 4200,
                "commentCount": 110,
                "collectCount": 320,
                "shareCount": 85
            },
            "statsV2": { "repostCount": "14" },
            "music": {
                "title": "Original Sound",
                "playUrl": "https://cdn.example.com/music.mp3"
            },
            "video": {
                "width": 1080,
                "height": 1920,
                "duration": 15,
                "VQScore": "78.45",
                "isBytevc1": 1,
                "PlayAddrStruct": {
                    "Width": 720,
                    "Height": 1280,
                    "DataSize": 1500000,
                    "UrlKey": "v09044_h264_720p_2000000",
                    "UrlList": ["https://v16.tiktokcdn.com/browser.mp4"]
                },
                "bitrateInfo": [
                    {
                        "GearName": "normal_720_0",
                        "Bitrate": 2000000,
                        "CodecType": "h264",
                        "FPS": 60,
                        "PlayAddr": {
                            "Width": 720,
                            "Height": 1280,
                            "DataSize": 1500000,
                            "UrlKey": "v09044_h264_720p_2000000",
                            "UrlList": ["https://v16.tiktokcdn.com/browser.mp4"]
                        }
                    }
                ]
            }
        })
    }

    fn sample_mobile_item() -> Value {
        json!({
            "aweme_id": "7508048429776407830",
            "desc": "Test clip #fyp",
            "create_time": 1730000000,
            "region": "TH",
            "status": {
                "is_prohibited": false,
                "in_reviewing": false,
                "private_status": 0,
                "is_delete": false
            },
            "author": {
                "nickname": "Swimz",
                "unique_id": "x1swimz",
                "verified": true
            },
            "statistics": {
                "play_count": 51000,
                "digg_count": 4300,
                "comment_count": 112,
                "collect_count": 325,
                "share_count": 88,
                "download_count": 42,
                "repost_count": 15
            },
            "video": {
                "width": 1080,
                "height": 1920,
                "duration": 15000,
                "is_bytevc1": 1,
                "play_addr": {
                    "width": 720,
                    "height": 1280,
                    "data_size": 1500000,
                    "url_key": "v09044_h264_720p_2000000",
                    "url_list": ["https://v16.tiktokcdn.com/browser_mob.mp4"]
                },
                "play_addr_bytevc1": {
                    "width": 1080,
                    "height": 1920,
                    "data_size": 3200000,
                    "url_key": "v09044_bytevc1_1080p_3400000",
                    "url_list": ["https://v16.tiktokcdn.com/hevc1080.mp4"]
                },
                "bit_rate": [
                    {
                        "gear_name": "normal_720_0",
                        "bit_rate": 2000000,
                        "is_bytevc1": 0,
                        "fps": 60,
                        "play_addr": {
                            "width": 720,
                            "height": 1280,
                            "data_size": 1500000,
                            "url_key": "v09044_h264_720p_2000000",
                            "url_list": ["https://v16.tiktokcdn.com/browser_mob.mp4"]
                        }
                    },
                    {
                        "gear_name": "adapt_lower_540_0",
                        "bit_rate": 900000,
                        "is_bytevc1": 0,
                        "fps": 30,
                        "play_addr": {
                            "width": 540,
                            "height": 960,
                            "data_size": 800000,
                            "url_key": "v09044_h264_540p_900000",
                            "url_list": ["https://v16.tiktokcdn.com/phone540.mp4"]
                        }
                    },
                    {
                        "gear_name": "bytevc1_1080_1",
                        "bit_rate": 3400000,
                        "is_bytevc1": 1,
                        "fps": 60,
                        "play_addr": {
                            "width": 1080,
                            "height": 1920,
                            "data_size": 3200000,
                            "url_key": "v09044_bytevc1_1080p_3400000",
                            "url_list": ["https://v16.tiktokcdn.com/hevc1080.mp4"]
                        }
                    }
                ]
            }
        })
    }

    #[tokio::test]
    async fn resolves_short_link_and_merges_web_plus_mobile_fixtures() {
        let mut redir_headers = BTreeMap::new();
        redir_headers.insert(
            "location".into(),
            "https://www.tiktok.com/@x1swimz/video/7508048429776407830".into(),
        );
        let mobile_payload = json!({ "aweme_details": [sample_mobile_item()] }).to_string();

        let mock = MockTransport::with_responses(vec![
            HttpResponse {
                status: 301,
                url: "https://vt.tiktok.com/ZSrTest/".into(),
                headers: redir_headers,
                set_cookies: BTreeMap::new(),
                body: String::new(),
            },
            HttpResponse {
                status: 200,
                url: "https://www.tiktok.com/@x1swimz/video/7508048429776407830".into(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: web_hydration_html(&sample_web_item()),
            },
            HttpResponse {
                status: 200,
                url: "https://api16-normal-c-useast1a.tiktokv.com/aweme/v1/multi/aweme/detail/"
                    .into(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: mobile_payload,
            },
        ]);

        let result = inspect_tiktok_with_transport(
            &mock,
            "https://vt.tiktok.com/ZSrTest/",
            &InspectOptions::default(),
        )
        .await
        .unwrap();

        assert!(result.ok);
        assert_eq!(result.information.id, "7508048429776407830");
        assert_eq!(result.information.region, "TH");
        assert_eq!(result.information.region_flag, "🇹🇭");
        assert_eq!(result.information.source, "Mobile");
        assert_eq!(result.statistics.views, 51000);
        assert_eq!(result.statistics.downloads, 42);
        assert!(result.statistics.downloads_available);
        assert_eq!(result.quality.vq_score, Some(78.45));
        assert_eq!(result.health.score, 100);
        assert_eq!(result.health.grade, "excellent");
        assert_eq!(result.quality.play_addr_bytevc1[0].resolution, "1080p60");
        assert_eq!(result.quality.phone.as_ref().unwrap().resolution, "540p30");

        let json_no_urls = format_json(&result, false, false).unwrap();
        assert!(!json_no_urls.contains("hevc1080.mp4"));
        let json_with_urls = format_json(&result, true, true).unwrap();
        assert!(json_with_urls.contains("hevc1080.mp4"));

        let th = format_text(&result, false, "th");
        assert!(th.contains("วิเคราะห์วิดีโอ"));
        assert!(th.contains("ยอดเยี่ยม"));
        let en = format_text(&result, true, "en");
        assert!(en.contains("VIDEO • ANALYTICS"));
        assert!(en.contains("hevc1080.mp4"));
    }

    #[tokio::test]
    async fn solves_slardar_waf_challenge_and_retries() {
        let base_bytes = b"slardar-seed";
        let nonce: u32 = 42;
        let mut ctx = Context::new(&SHA256);
        ctx.update(base_bytes);
        ctx.update(nonce.to_string().as_bytes());
        let expected = ctx.finish();

        let challenge = json!({
            "v": {
                "a": STANDARD.encode(base_bytes),
                "c": STANDARD.encode(expected.as_ref()),
            }
        });
        let cs_b64 = STANDARD.encode(challenge.to_string().as_bytes());
        let waf_html = format!(
            "<div id=\"cs\" class=\"{cs_b64}\"></div><div id=\"wci\" class=\"_wafchallengeid\"></div><div id=\"rci\" class=\"r_cookie\"></div><div id=\"rs\" class=\"r_val\"></div>"
        );
        let mobile_payload = json!({ "aweme_details": [sample_mobile_item()] }).to_string();

        let mock = MockTransport::with_responses(vec![
            HttpResponse {
                status: 200,
                url: "https://www.tiktok.com/@x1swimz/video/7508048429776407830".into(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: waf_html,
            },
            HttpResponse {
                status: 200,
                url: "https://www.tiktok.com/@x1swimz/video/7508048429776407830".into(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: web_hydration_html(&sample_web_item()),
            },
            HttpResponse {
                status: 200,
                url: "https://api16-normal-c-useast1a.tiktokv.com/aweme/v1/multi/aweme/detail/"
                    .into(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: mobile_payload,
            },
        ]);

        let result = inspect_tiktok_with_transport(
            &mock,
            "https://www.tiktok.com/@x1swimz/video/7508048429776407830",
            &InspectOptions::default(),
        )
        .await
        .unwrap();
        assert_eq!(result.information.id, "7508048429776407830");

        let reqs = mock.requests.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        let retry_cookies = &reqs[1].1.cookies;
        assert!(retry_cookies.contains_key("_wafchallengeid"));
        assert_eq!(
            retry_cookies.get("r_cookie").map(String::as_str),
            Some("r_val")
        );
    }

    #[test]
    fn computes_health_penalties_for_missing_hevc_and_low_vq() {
        let mut item = sample_web_item();
        item["video"]["VQScore"] = json!("45.0");
        let res = build_result(
            Some(&item),
            None,
            "https://www.tiktok.com/@a/video/1",
            vec![],
        );
        // -15 (no_hevc) - 20 (very_low_vq) = 65 -> fair
        assert_eq!(res.health.score, 65);
        assert_eq!(res.health.grade, "fair");
        assert!(res.health.issues.contains(&"no_hevc".to_string()));
        assert!(res.health.issues.contains(&"very_low_vq".to_string()));
    }
}

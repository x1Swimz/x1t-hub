use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, COOKIE, SET_COOKIE, USER_AGENT};
use reqwest::redirect::Policy;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use uuid::Uuid;
use x1t_core::win_job::ChildJob;
use x1t_core::{Result, X1tError};

pub const ENV_TLS_BINARY: &str = "X1T_CHECKER_TLS_BINARY";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Selectable HTTP/TLS transport backend for `x1t-checker`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportKind {
    Rustls,
    ExternalImpersonate { binary_path: PathBuf },
}

pub fn resolve_transport_kind(override_binary: Option<&str>) -> TransportKind {
    if let Some(raw) = override_binary.map(str::trim).filter(|s| !s.is_empty()) {
        return TransportKind::ExternalImpersonate {
            binary_path: PathBuf::from(raw),
        };
    }
    TransportKind::Rustls
}

pub fn transport_kind_from_env() -> TransportKind {
    let val = std::env::var(ENV_TLS_BINARY).ok();
    resolve_transport_kind(val.as_deref())
}

pub fn build_transport(kind: &TransportKind) -> Result<Arc<dyn HttpTransport>> {
    match kind {
        TransportKind::Rustls => Ok(Arc::new(ReqwestTransport::new()?)),
        TransportKind::ExternalImpersonate { binary_path } => {
            if !binary_path.is_file() {
                return Err(X1tError::FileOrPatch(format!(
                    "Browser-TLS helper binary not found: {}",
                    binary_path.display()
                )));
            }
            Ok(Arc::new(ExternalTlsTransport::new(binary_path.clone())))
        }
    }
}

pub fn build_default_transport() -> Result<Arc<dyn HttpTransport>> {
    let kind = transport_kind_from_env();
    match &kind {
        TransportKind::Rustls => build_transport(&kind),
        TransportKind::ExternalImpersonate { binary_path } => match build_transport(&kind) {
            Ok(transport) => Ok(transport),
            Err(err) => {
                tracing::warn!(
                    path = %binary_path.display(),
                    "External browser-TLS binary unavailable ({err}); falling back to ReqwestTransport"
                );
                Ok(Arc::new(ReqwestTransport::new()?))
            }
        },
    }
}

const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36";

/// Normalized HTTP response returned by an [`HttpTransport`] implementation.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub set_cookies: BTreeMap<String, String>,
    pub body: String,
}

/// Per-request configuration passed to [`HttpTransport`].
#[derive(Debug, Clone)]
pub struct RequestOptions {
    pub headers: BTreeMap<String, String>,
    pub cookies: BTreeMap<String, String>,
    pub follow_redirects: bool,
    pub timeout: Duration,
}

impl Default for RequestOptions {
    fn default() -> Self {
        Self {
            headers: BTreeMap::new(),
            cookies: BTreeMap::new(),
            follow_redirects: false,
            timeout: Duration::from_secs(30),
        }
    }
}

/// Swappable HTTP transport abstraction so a TLS-impersonating backend can replace `reqwest` cleanly.
#[async_trait]
pub trait HttpTransport: Send + Sync {
    async fn get_text(&self, url: &str, opts: &RequestOptions) -> Result<HttpResponse>;

    async fn post_form(
        &self,
        url: &str,
        form: &[(String, String)],
        opts: &RequestOptions,
    ) -> Result<HttpResponse>;

    async fn download_to_file(
        &self,
        url: &str,
        out_path: &Path,
        opts: &RequestOptions,
    ) -> Result<u64>;
}

/// Default [`HttpTransport`] backed by `reqwest` + `rustls` with Chrome-like headers.
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    no_redirect: reqwest::Client,
    redirect: reqwest::Client,
}

impl ReqwestTransport {
    /// Construct a `ReqwestTransport` configured with `rustls` and Chrome-like default headers.
    pub fn new() -> Result<Self> {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(USER_AGENT, HeaderValue::from_static(CHROME_USER_AGENT));
        default_headers.insert(
            "Accept",
            HeaderValue::from_static(
                "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
            ),
        );
        default_headers.insert(
            "Accept-Language",
            HeaderValue::from_static("en-US,en;q=0.9"),
        );
        default_headers.insert("Sec-Fetch-Dest", HeaderValue::from_static("document"));
        default_headers.insert("Sec-Fetch-Mode", HeaderValue::from_static("navigate"));
        default_headers.insert("Sec-Fetch-Site", HeaderValue::from_static("none"));
        default_headers.insert("Upgrade-Insecure-Requests", HeaderValue::from_static("1"));

        let mut no_redirect_builder = reqwest::Client::builder()
            .use_rustls_tls()
            .default_headers(default_headers.clone())
            .redirect(Policy::none());

        let mut redirect_builder = reqwest::Client::builder()
            .use_rustls_tls()
            .default_headers(default_headers)
            .redirect(Policy::limited(10));

        for env_key in ["SSL_CERT_FILE", "CURL_CA_BUNDLE"] {
            if let Ok(path) = std::env::var(env_key) {
                let trimmed = path.trim();
                if !trimmed.is_empty() {
                    if let Ok(pem) = std::fs::read(trimmed) {
                        if let Ok(cert) = reqwest::Certificate::from_pem(&pem) {
                            no_redirect_builder =
                                no_redirect_builder.add_root_certificate(cert.clone());
                            redirect_builder = redirect_builder.add_root_certificate(cert);
                        }
                    }
                }
            }
        }

        let no_redirect = no_redirect_builder
            .build()
            .map_err(|e| X1tError::Network(format!("failed to initialize HTTP client: {e}")))?;

        let redirect = redirect_builder
            .build()
            .map_err(|e| X1tError::Network(format!("failed to initialize HTTP client: {e}")))?;

        Ok(Self {
            no_redirect,
            redirect,
        })
    }

    fn client(&self, follow_redirects: bool) -> &reqwest::Client {
        if follow_redirects {
            &self.redirect
        } else {
            &self.no_redirect
        }
    }
}

fn build_headers(opts: &RequestOptions) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    for (k, v) in &opts.headers {
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| X1tError::Usage(format!("invalid header name '{k}': {e}")))?;
        let val = HeaderValue::from_str(v)
            .map_err(|e| X1tError::Usage(format!("invalid header value for '{k}': {e}")))?;
        map.insert(name, val);
    }
    if !opts.cookies.is_empty() {
        let cookie_header = opts
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        let val = HeaderValue::from_str(&cookie_header)
            .map_err(|e| X1tError::Usage(format!("invalid Cookie header: {e}")))?;
        map.insert(COOKIE, val);
    }
    Ok(map)
}

fn parse_response_headers(
    headers: &HeaderMap,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut flat = BTreeMap::new();
    let mut set_cookies = BTreeMap::new();
    for (name, value) in headers {
        if let Ok(text) = value.to_str() {
            let lower = name.as_str().to_ascii_lowercase();
            if *name == SET_COOKIE {
                if let Some(pair) = text.split(';').next() {
                    if let Some((ck, cv)) = pair.split_once('=') {
                        let ck = ck.trim();
                        if !ck.is_empty() {
                            set_cookies.insert(ck.to_string(), cv.trim().to_string());
                        }
                    }
                }
            }
            flat.insert(lower, text.to_string());
        }
    }
    (flat, set_cookies)
}

async fn read_http_response(resp: reqwest::Response) -> Result<HttpResponse> {
    let status = resp.status().as_u16();
    let url = resp.url().to_string();
    let (headers, set_cookies) = parse_response_headers(resp.headers());
    let body = resp
        .text()
        .await
        .map_err(|e| X1tError::Network(format!("failed to read HTTP response body: {e}")))?;
    Ok(HttpResponse {
        status,
        url,
        headers,
        set_cookies,
        body,
    })
}

pub(crate) fn part_path(out_path: &Path) -> PathBuf {
    let mut os = out_path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

#[async_trait]
impl HttpTransport for ReqwestTransport {
    async fn get_text(&self, url: &str, opts: &RequestOptions) -> Result<HttpResponse> {
        let headers = build_headers(opts)?;
        let resp = self
            .client(opts.follow_redirects)
            .get(url)
            .headers(headers)
            .timeout(opts.timeout)
            .send()
            .await
            .map_err(|e| X1tError::Network(format!("HTTP GET failed: {e}")))?;
        read_http_response(resp).await
    }

    async fn post_form(
        &self,
        url: &str,
        form: &[(String, String)],
        opts: &RequestOptions,
    ) -> Result<HttpResponse> {
        let headers = build_headers(opts)?;
        let resp = self
            .client(opts.follow_redirects)
            .post(url)
            .headers(headers)
            .form(form)
            .timeout(opts.timeout)
            .send()
            .await
            .map_err(|e| X1tError::Network(format!("HTTP POST failed: {e}")))?;
        read_http_response(resp).await
    }

    async fn download_to_file(
        &self,
        url: &str,
        out_path: &Path,
        opts: &RequestOptions,
    ) -> Result<u64> {
        let headers = build_headers(opts)?;
        let resp = self
            .client(true)
            .get(url)
            .headers(headers)
            .timeout(opts.timeout)
            .send()
            .await
            .map_err(|e| X1tError::Network(format!("CDN download failed: {e}")))?;

        let status = resp.status().as_u16();
        if status != 200 {
            return Err(X1tError::Network(format!(
                "TikTok CDN returned HTTP {status}"
            )));
        }

        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent).await?;
        }

        let part = part_path(out_path);
        let write_result = async {
            let mut file = tokio::fs::File::create(&part).await?;
            let mut stream = resp.bytes_stream();
            let mut written: u64 = 0;
            while let Some(chunk) = stream.next().await {
                let bytes =
                    chunk.map_err(|e| X1tError::Network(format!("stream read error: {e}")))?;
                if !bytes.is_empty() {
                    file.write_all(&bytes).await?;
                    written += bytes.len() as u64;
                }
            }
            file.flush().await?;
            drop(file);
            tokio::fs::rename(&part, out_path).await?;
            Ok::<u64, X1tError>(written)
        }
        .await;

        if write_result.is_err() {
            let _ = tokio::fs::remove_file(&part).await;
        }
        write_result
    }
}

/// [`HttpTransport`] backed by an external browser-TLS helper binary (e.g., `curl-impersonate`).
#[derive(Debug, Clone)]
pub struct ExternalTlsTransport {
    binary_path: PathBuf,
}

impl ExternalTlsTransport {
    pub fn new(binary_path: PathBuf) -> Self {
        Self { binary_path }
    }

    pub fn binary_path(&self) -> &Path {
        &self.binary_path
    }

    fn configure_cmd(&self, args: &[String]) -> Command {
        let mut cmd = Command::new(&self.binary_path);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd
    }

    async fn run_command(
        &self,
        args: &[String],
        timeout: Duration,
    ) -> Result<std::process::Output> {
        let child = self
            .configure_cmd(args)
            .spawn()
            .map_err(|e| X1tError::Network(format!("failed to spawn TLS helper: {e}")))?;
        let job = ChildJob::new();
        if let (Some(ref j), Some(pid)) = (&job, child.id()) {
            j.assign_pid(pid);
        }
        let out = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| {
                if let Some(ref j) = job {
                    j.terminate();
                }
                X1tError::Network("browser-TLS helper timed out".into())
            })?
            .map_err(|e| X1tError::Network(format!("browser-TLS helper wait failed: {e}")))?;
        Ok(out)
    }

    async fn exec_text_request(
        &self,
        url: &str,
        form: Option<&[(String, String)]>,
        opts: &RequestOptions,
    ) -> Result<HttpResponse> {
        let hdr_path =
            std::env::temp_dir().join(format!("x1t_chk_hdr_{}.txt", Uuid::new_v4().simple()));
        let mut args = vec![
            "-sS".to_string(),
            "--max-time".to_string(),
            opts.timeout.as_secs().max(1).to_string(),
            "-D".to_string(),
            hdr_path.to_string_lossy().into_owned(),
            "-w".to_string(),
            "\n%{http_code}\n%{url_effective}".to_string(),
        ];
        if opts.follow_redirects {
            args.push("-L".into());
            args.push("--max-redirs".into());
            args.push("10".into());
        }
        append_header_args(&mut args, opts);
        if let Some(pairs) = form {
            args.push("-X".into());
            args.push("POST".into());
            for (k, v) in pairs {
                args.push("--data-urlencode".into());
                args.push(format!("{k}={v}"));
            }
        }
        args.push("--".into());
        args.push(url.to_string());

        let out_res = self
            .run_command(&args, opts.timeout + Duration::from_secs(5))
            .await;
        let hdr_raw = tokio::fs::read_to_string(&hdr_path)
            .await
            .unwrap_or_default();
        let _ = tokio::fs::remove_file(&hdr_path).await;

        let out = out_res?;
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(X1tError::Network(if stderr.is_empty() {
                format!("browser-TLS helper exited with {}", out.status)
            } else {
                stderr
            }));
        }

        let stdout = String::from_utf8_lossy(&out.stdout);
        let (body, status, final_url) = split_curl_writeout(&stdout, url)?;
        let (headers, set_cookies) = parse_curl_header_dump(&hdr_raw);
        Ok(HttpResponse {
            status,
            url: final_url,
            headers,
            set_cookies,
            body,
        })
    }
}

fn append_header_args(args: &mut Vec<String>, opts: &RequestOptions) {
    if !opts
        .headers
        .keys()
        .any(|k| k.eq_ignore_ascii_case("user-agent"))
    {
        args.push("-H".into());
        args.push(format!("User-Agent: {CHROME_USER_AGENT}"));
    }
    for (k, v) in &opts.headers {
        args.push("-H".into());
        args.push(format!("{k}: {v}"));
    }
    if !opts.cookies.is_empty() {
        let cookie_header = opts
            .cookies
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        args.push("-H".into());
        args.push(format!("Cookie: {cookie_header}"));
    }
}

pub(crate) fn split_curl_writeout(
    stdout: &str,
    fallback_url: &str,
) -> Result<(String, u16, String)> {
    let trimmed = stdout.trim_end_matches(&['\r', '\n'][..]);
    let Some((head, url_part)) = trimmed.rsplit_once('\n') else {
        return Err(X1tError::Network(
            "browser-TLS helper produced malformed output".into(),
        ));
    };
    let (body, code_part) = head.rsplit_once('\n').unwrap_or(("", head));
    let status = code_part.trim().parse::<u16>().map_err(|_| {
        X1tError::Network(format!("invalid HTTP status from TLS helper: {code_part}"))
    })?;
    let eff_url = url_part.trim();
    Ok((
        body.to_string(),
        status,
        if eff_url.is_empty() {
            fallback_url.to_string()
        } else {
            eff_url.to_string()
        },
    ))
}

pub(crate) fn parse_curl_header_dump(
    raw: &str,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let normalized = raw.replace("\r\n", "\n");
    let last_block = normalized
        .split("\n\n")
        .map(str::trim)
        .filter(|b| b.starts_with("HTTP/"))
        .last()
        .unwrap_or("");

    let mut headers = BTreeMap::new();
    let mut set_cookies = BTreeMap::new();
    for line in last_block.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let lower = name.trim().to_ascii_lowercase();
        let val = value.trim();
        if lower == "set-cookie" {
            if let Some(pair) = val.split(';').next() {
                if let Some((ck, cv)) = pair.split_once('=') {
                    let ck = ck.trim();
                    if !ck.is_empty() {
                        set_cookies.insert(ck.to_string(), cv.trim().to_string());
                    }
                }
            }
        }
        headers.insert(lower, val.to_string());
    }
    (headers, set_cookies)
}

#[async_trait]
impl HttpTransport for ExternalTlsTransport {
    async fn get_text(&self, url: &str, opts: &RequestOptions) -> Result<HttpResponse> {
        self.exec_text_request(url, None, opts).await
    }

    async fn post_form(
        &self,
        url: &str,
        form: &[(String, String)],
        opts: &RequestOptions,
    ) -> Result<HttpResponse> {
        self.exec_text_request(url, Some(form), opts).await
    }

    async fn download_to_file(
        &self,
        url: &str,
        out_path: &Path,
        opts: &RequestOptions,
    ) -> Result<u64> {
        if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            tokio::fs::create_dir_all(parent).await?;
        }
        let part = part_path(out_path);
        let mut args = vec![
            "-f".to_string(),
            "-sS".to_string(),
            "-L".to_string(),
            "--max-redirs".to_string(),
            "10".to_string(),
            "--max-time".to_string(),
            opts.timeout.as_secs().max(1).to_string(),
            "-o".to_string(),
            part.to_string_lossy().into_owned(),
        ];
        append_header_args(&mut args, opts);
        args.push("--".into());
        args.push(url.to_string());

        let out = self
            .run_command(&args, opts.timeout + Duration::from_secs(5))
            .await;
        match out {
            Ok(o) if o.status.success() => {
                let len = tokio::fs::metadata(&part).await?.len();
                tokio::fs::rename(&part, out_path).await?;
                Ok(len)
            }
            Ok(o) => {
                let _ = tokio::fs::remove_file(&part).await;
                let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
                Err(X1tError::Network(if stderr.is_empty() {
                    format!(
                        "CDN download via browser-TLS helper failed with {}",
                        o.status
                    )
                } else {
                    stderr
                }))
            }
            Err(err) => {
                let _ = tokio::fs::remove_file(&part).await;
                Err(err)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StaticMockTransport;

    #[async_trait]
    impl HttpTransport for StaticMockTransport {
        async fn get_text(&self, url: &str, _opts: &RequestOptions) -> Result<HttpResponse> {
            Ok(HttpResponse {
                status: 200,
                url: url.to_string(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: "mock-ok".into(),
            })
        }

        async fn post_form(
            &self,
            url: &str,
            _form: &[(String, String)],
            _opts: &RequestOptions,
        ) -> Result<HttpResponse> {
            Ok(HttpResponse {
                status: 200,
                url: url.to_string(),
                headers: BTreeMap::new(),
                set_cookies: BTreeMap::new(),
                body: "mock-post".into(),
            })
        }

        async fn download_to_file(
            &self,
            _url: &str,
            _out_path: &Path,
            _opts: &RequestOptions,
        ) -> Result<u64> {
            Ok(42)
        }
    }

    #[test]
    fn resolves_transport_kind_and_rejects_missing_external_binary() {
        assert_eq!(resolve_transport_kind(None), TransportKind::Rustls);
        assert_eq!(resolve_transport_kind(Some("   ")), TransportKind::Rustls);
        assert_eq!(
            resolve_transport_kind(Some("C:\\tools\\curl_chrome136.exe")),
            TransportKind::ExternalImpersonate {
                binary_path: PathBuf::from("C:\\tools\\curl_chrome136.exe")
            }
        );

        assert!(build_transport(&TransportKind::Rustls).is_ok());
        let missing = TransportKind::ExternalImpersonate {
            binary_path: PathBuf::from("Z:\\nonexistent\\curl_chrome136.exe"),
        };
        assert!(build_transport(&missing).is_err());
    }

    #[test]
    fn parses_multi_redirect_curl_headers_and_writeout() {
        let dump = "HTTP/1.1 302 Found\r\nLocation: https://www.tiktok.com/next\r\nSet-Cookie: ignore=1\r\n\r\nHTTP/2 200\r\nContent-Type: text/html\r\nSet-Cookie: tt_chain_token=abc123; Path=/; HttpOnly\r\n\r\n";
        let (headers, cookies) = parse_curl_header_dump(dump);
        assert_eq!(
            headers.get("content-type").map(String::as_str),
            Some("text/html")
        );
        assert_eq!(
            cookies.get("tt_chain_token").map(String::as_str),
            Some("abc123")
        );
        assert!(!cookies.contains_key("ignore"));

        let (body, status, url) = split_curl_writeout(
            "<html>ok</html>\n200\nhttps://www.tiktok.com/next\n",
            "https://t.co",
        )
        .expect("writeout");
        assert_eq!(body, "<html>ok</html>");
        assert_eq!(status, 200);
        assert_eq!(url, "https://www.tiktok.com/next");
    }

    #[tokio::test]
    async fn trait_object_transport_executes_cleanly() {
        let transport: Arc<dyn HttpTransport> = Arc::new(StaticMockTransport);
        let resp = transport
            .get_text("https://example.com", &RequestOptions::default())
            .await
            .expect("mock get");
        assert_eq!(resp.status, 200);
        assert_eq!(resp.body, "mock-ok");
    }
}

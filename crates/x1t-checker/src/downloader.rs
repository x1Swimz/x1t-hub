use crate::transport::{build_default_transport, HttpTransport, RequestOptions};
use std::path::Path;
use std::time::Duration;
use x1t_core::{Result, X1tError};

/// Download a signed TikTok CDN stream URL via an explicit [`HttpTransport`].
pub async fn download_cdn_with_transport(
    transport: &dyn HttpTransport,
    url: &str,
    out: &Path,
) -> Result<()> {
    if !url.starts_with("https://") {
        return Err(X1tError::Usage("https URL required".into()));
    }
    let mut opts = RequestOptions {
        timeout: Duration::from_secs(60),
        follow_redirects: true,
        ..RequestOptions::default()
    };
    opts.headers
        .insert("Referer".into(), "https://www.tiktok.com/".into());
    transport.download_to_file(url, out, &opts).await?;
    Ok(())
}

/// Download a signed TikTok CDN stream URL to `out` (via `<out>.part` + atomic rename).
pub async fn download_cdn(url: &str, out: &Path) -> Result<()> {
    if !url.starts_with("https://") {
        return Err(X1tError::Usage("https URL required".into()));
    }
    let transport = build_default_transport()?;
    download_cdn_with_transport(transport.as_ref(), url, out).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::HttpResponse;
    use async_trait::async_trait;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct MockDownloadTransport {
        payload: Vec<u8>,
        status: u16,
        captured_referer: Arc<Mutex<Option<String>>>,
    }

    #[async_trait]
    impl HttpTransport for MockDownloadTransport {
        async fn get_text(&self, _url: &str, _opts: &RequestOptions) -> Result<HttpResponse> {
            unreachable!()
        }

        async fn post_form(
            &self,
            _url: &str,
            _form: &[(String, String)],
            _opts: &RequestOptions,
        ) -> Result<HttpResponse> {
            unreachable!()
        }

        async fn download_to_file(
            &self,
            _url: &str,
            out_path: &Path,
            opts: &RequestOptions,
        ) -> Result<u64> {
            *self.captured_referer.lock().unwrap() = opts.headers.get("Referer").cloned();
            if self.status != 200 {
                return Err(X1tError::Network(format!(
                    "TikTok CDN returned HTTP {}",
                    self.status
                )));
            }
            let part = crate::transport::part_path(out_path);
            std::fs::write(&part, &self.payload)?;
            std::fs::rename(&part, out_path)?;
            Ok(self.payload.len() as u64)
        }
    }

    #[tokio::test]
    async fn download_cdn_rejects_non_https_with_usage_error() {
        let dir = std::env::temp_dir().join(format!("x1t_dl_test_{}", uuid::Uuid::new_v4()));
        let out = dir.join("video.mp4");
        let err = download_cdn("http://example.com/v.mp4", &out)
            .await
            .unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }

    #[tokio::test]
    async fn download_cdn_sets_tiktok_referer_and_writes_atomically() {
        let dir = std::env::temp_dir().join(format!("x1t_dl_ok_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("clip.mp4");
        let transport = MockDownloadTransport {
            payload: b"ftypisom".to_vec(),
            status: 200,
            captured_referer: Arc::new(Mutex::new(None)),
        };

        download_cdn_with_transport(&transport, "https://v16.tiktokcdn.com/video.mp4", &out)
            .await
            .unwrap();

        assert_eq!(
            transport.captured_referer.lock().unwrap().as_deref(),
            Some("https://www.tiktok.com/")
        );
        assert_eq!(std::fs::read(&out).unwrap(), b"ftypisom");
        assert!(!crate::transport::part_path(&out).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

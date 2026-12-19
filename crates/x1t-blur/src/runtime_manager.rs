use crate::rife::{
    discover_native_runtime, discover_native_runtime_in, managed_ort_gpu_dir, vs_plugins_dir,
};
use crate::BlurError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RuntimeInstallStatus {
    pub ort_ready: bool,
    pub models_ready: bool,
    pub native_ready: bool,
    pub gpu_pack_installed: bool,
    pub ort_gpu_dir: String,
    pub ort_dll_path: Option<String>,
    pub runtime_dir: String,
    pub installed_models: Vec<String>,
    pub available_backends: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeInstallProgress {
    pub component: String,
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub message: String,
}

/// Inspect installed ONNX Runtime libraries and RIFE `.onnx` models (including `~/.x1t-hub/vs-plugins`).
pub fn inspect_runtime_status(svfi_dir: Option<&Path>) -> RuntimeInstallStatus {
    let discovery = discover_native_runtime(svfi_dir);
    status_from_discovery(&discovery)
}

pub fn inspect_runtime_status_in(
    runtime_root: &Path,
    vs_plugins: &Path,
    svfi_dir: Option<&Path>,
) -> RuntimeInstallStatus {
    let discovery = discover_native_runtime_in(runtime_root, vs_plugins, svfi_dir);
    status_from_discovery(&discovery)
}

fn is_gpu_pack_ready_in(dir: &Path) -> bool {
    dir.join("onnxruntime.dll").is_file()
        && dir.join("onnxruntime_providers_cuda.dll").is_file()
        && dir.join("cudart64_12.dll").is_file()
        && dir.join("cufft64_11.dll").is_file()
}

fn status_from_discovery(discovery: &crate::rife::NativeRuntimeDiscovery) -> RuntimeInstallStatus {
    let ort_ready = discovery.ort_dll.is_some();
    let models_ready = !discovery.discovered_models.is_empty();
    let gpu_dir = managed_ort_gpu_dir();
    RuntimeInstallStatus {
        ort_ready,
        models_ready,
        native_ready: ort_ready && models_ready,
        gpu_pack_installed: is_gpu_pack_ready_in(&gpu_dir),
        ort_gpu_dir: gpu_dir.to_string_lossy().into_owned(),
        ort_dll_path: discovery
            .ort_dll
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        runtime_dir: discovery
            .models_dir
            .parent()
            .unwrap_or(&discovery.models_dir)
            .to_string_lossy()
            .into_owned(),
        installed_models: discovery.discovered_models.clone(),
        available_backends: discovery.available_backends.clone(),
    }
}

/// Validate a local `.onnx` model file and copy it atomically into `models_dir`.
pub fn import_local_model(src_path: &Path, models_dir: &Path) -> Result<PathBuf, BlurError> {
    if !src_path.is_file() {
        return Err(BlurError::InvalidConfig(format!(
            "Model file not found: {}",
            src_path.display()
        )));
    }
    let ext_ok = src_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("onnx"));
    if !ext_ok {
        return Err(BlurError::InvalidConfig(
            "Selected file must have a .onnx extension".into(),
        ));
    }

    let meta = std::fs::metadata(src_path)?;
    if meta.len() == 0 {
        return Err(BlurError::InvalidConfig(
            "Selected .onnx model file is empty".into(),
        ));
    }

    let raw_name = src_path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| BlurError::InvalidConfig("Invalid model filename".into()))?;
    let clean_name = raw_name.trim();
    if clean_name.is_empty()
        || clean_name == "."
        || clean_name == ".."
        || clean_name.contains('/')
        || clean_name.contains('\\')
        || clean_name.contains('\0')
        || clean_name.contains("..")
    {
        return Err(BlurError::InvalidConfig(format!(
            "Unsafe model filename: '{clean_name}'"
        )));
    }

    std::fs::create_dir_all(models_dir)?;
    let dest = models_dir.join(clean_name);
    let tmp = models_dir.join(format!("{clean_name}.tmp"));
    let _ = std::fs::remove_file(&tmp);

    {
        let mut src = std::fs::File::open(src_path)?;
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut src, &mut out)?;
        std::io::Write::flush(&mut out)?;
    }

    if dest.exists() {
        let _ = std::fs::remove_file(&dest);
    }
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

#[cfg(test)]
mod import_tests {
    use super::*;

    #[test]
    fn import_local_model_copies_valid_onnx_and_rejects_bad_inputs() {
        let base = std::env::temp_dir().join(format!("x1t-import-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src_dir = base.join("src");
        let models_dir = base.join("models");
        std::fs::create_dir_all(&src_dir).unwrap();

        let valid_src = src_dir.join("rife_v4.26_custom_scale05.onnx");
        std::fs::write(&valid_src, b"onnx-weights-bytes").unwrap();
        let imported = import_local_model(&valid_src, &models_dir).expect("valid import");
        assert_eq!(imported, models_dir.join("rife_v4.26_custom_scale05.onnx"));
        assert_eq!(std::fs::read(&imported).unwrap(), b"onnx-weights-bytes");
        assert!(!models_dir
            .join("rife_v4.26_custom_scale05.onnx.tmp")
            .exists());

        let bad_ext = src_dir.join("weights.bin");
        std::fs::write(&bad_ext, b"123").unwrap();
        assert!(import_local_model(&bad_ext, &models_dir).is_err());

        let empty_onnx = src_dir.join("empty.onnx");
        std::fs::write(&empty_onnx, b"").unwrap();
        assert!(import_local_model(&empty_onnx, &models_dir).is_err());

        let traversal_name = src_dir.join("bad..model.onnx");
        std::fs::write(&traversal_name, b"123").unwrap();
        assert!(import_local_model(&traversal_name, &models_dir).is_err());

        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(feature = "native-ort")]
mod downloader {
    use super::*;
    use crate::manifest::RuntimeManifest;
    use crate::settings::ScaleVariant;
    use crate::BlurError;
    use futures_util::StreamExt;
    use sha2::{Digest, Sha256};
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::io::AsyncWriteExt;

    fn validate_sha256_hex(expected: &str) -> Result<String, BlurError> {
        let trimmed = expected.trim().to_ascii_lowercase();
        if trimmed.len() != 64 || !trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(BlurError::InvalidConfig(format!(
                "Invalid SHA-256 hash in manifest: '{expected}'"
            )));
        }
        Ok(trimmed)
    }

    fn hex_digest(bytes: &[u8]) -> String {
        use std::fmt::Write;
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    /// Stream `url` to `<dest_path>.tmp`, verify SHA-256, and atomically rename to `dest_path`.
    pub async fn download_and_verify(
        client: &reqwest::Client,
        url: &str,
        expected_sha256: &str,
        dest_path: &Path,
        component: &str,
        cancel: &AtomicBool,
        on_progress: &mut impl FnMut(RuntimeInstallProgress),
    ) -> Result<(), BlurError> {
        if cancel.load(Ordering::SeqCst) {
            return Err(BlurError::Cancelled);
        }

        let expected = validate_sha256_hex(expected_sha256)?;
        if let Some(parent) = dest_path.parent() {
            std::fs::create_dir_all(parent)?;
        }

        let tmp_path = dest_path.with_extension("tmp");
        let _ = std::fs::remove_file(&tmp_path);

        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| BlurError::Subprocess(format!("download request failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(BlurError::Subprocess(format!(
                "download failed with HTTP {} for {url}",
                resp.status()
            )));
        }

        let total_bytes = resp.content_length().unwrap_or(0);
        let mut stream = resp.bytes_stream();
        let mut file = tokio::fs::File::create(&tmp_path).await?;
        let mut hasher = Sha256::new();
        let mut downloaded_bytes: u64 = 0;

        on_progress(RuntimeInstallProgress {
            component: component.to_string(),
            stage: "downloading".to_string(),
            downloaded_bytes: 0,
            total_bytes,
            percent: 0.0,
            message: format!("Downloading {component}..."),
        });

        while let Some(chunk_res) = stream.next().await {
            if cancel.load(Ordering::SeqCst) {
                drop(file);
                let _ = std::fs::remove_file(&tmp_path);
                return Err(BlurError::Cancelled);
            }
            let chunk = chunk_res.map_err(|e| {
                let _ = std::fs::remove_file(&tmp_path);
                BlurError::Subprocess(format!("download stream error: {e}"))
            })?;
            hasher.update(&chunk);
            if let Err(e) = file.write_all(&chunk).await {
                drop(file);
                let _ = std::fs::remove_file(&tmp_path);
                return Err(BlurError::Io(e));
            }
            downloaded_bytes += chunk.len() as u64;
            let percent = if total_bytes > 0 {
                ((downloaded_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0)
            } else {
                0.0
            };
            on_progress(RuntimeInstallProgress {
                component: component.to_string(),
                stage: "downloading".to_string(),
                downloaded_bytes,
                total_bytes,
                percent,
                message: format!("Downloading {component}..."),
            });
        }

        file.flush().await?;
        drop(file);

        let actual = hex_digest(&hasher.finalize());
        if actual != expected {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(BlurError::Subprocess(format!(
                "SHA-256 mismatch for {component}: expected {expected}, got {actual}"
            )));
        }

        if dest_path.exists() {
            let _ = std::fs::remove_file(dest_path);
        }
        std::fs::rename(&tmp_path, dest_path)?;
        Ok(())
    }

    /// Extract a single file matching `entry_suffix` from a ZIP/NUPKG archive atomically to `dest_dll`.
    pub fn extract_dll_from_zip(
        archive_path: &Path,
        entry_suffix: &str,
        dest_dll: &Path,
    ) -> Result<(), BlurError> {
        let file = std::fs::File::open(archive_path)?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| BlurError::Subprocess(format!("failed to open archive: {e}")))?;

        let norm_suffix = entry_suffix.replace('\\', "/").to_ascii_lowercase();
        let mut matched_idx = None;
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|e| BlurError::Subprocess(format!("zip entry error: {e}")))?;
            let name = entry.name().replace('\\', "/").to_ascii_lowercase();
            if name == norm_suffix || name.ends_with(&norm_suffix) {
                matched_idx = Some(i);
                break;
            }
        }

        let idx = matched_idx.ok_or_else(|| {
            BlurError::Subprocess(format!(
                "archive {} missing expected entry {entry_suffix}",
                archive_path.display()
            ))
        })?;

        if let Some(parent) = dest_dll.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp_dll = dest_dll.with_extension("dll.tmp");
        let _ = std::fs::remove_file(&tmp_dll);

        {
            let mut entry = archive
                .by_index(idx)
                .map_err(|e| BlurError::Subprocess(format!("zip read error: {e}")))?;
            let mut out = std::fs::File::create(&tmp_dll)?;
            std::io::copy(&mut entry, &mut out)?;
            out.flush()?;
        }

        if dest_dll.exists() {
            let _ = std::fs::remove_file(dest_dll);
        }
        std::fs::rename(&tmp_dll, dest_dll)?;
        Ok(())
    }

    /// Extract all `.dll` files whose basename matches any prefix in `prefixes` into `dest_dir`.
    pub fn extract_matching_dlls_from_zip(
        archive_path: &Path,
        prefixes: &[&str],
        dest_dir: &Path,
    ) -> Result<Vec<PathBuf>, BlurError> {
        let file = std::fs::File::open(archive_path)?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| BlurError::Subprocess(format!("failed to open archive: {e}")))?;

        std::fs::create_dir_all(dest_dir)?;
        let norm_prefixes: Vec<String> = prefixes
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .collect();
        let mut extracted = Vec::new();

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| BlurError::Subprocess(format!("zip entry error: {e}")))?;
            if entry.is_dir() {
                continue;
            }
            let entry_name = entry.name().replace('\\', "/");
            let Some(basename) = entry_name.rsplit('/').next() else {
                continue;
            };
            let lower = basename.to_ascii_lowercase();
            if !lower.ends_with(".dll") {
                continue;
            }
            if !norm_prefixes
                .iter()
                .any(|p| lower == *p || lower.starts_with(p))
            {
                continue;
            }

            let dest_dll = dest_dir.join(basename);
            let tmp_dll = dest_dir.join(format!("{basename}.tmp"));
            let _ = std::fs::remove_file(&tmp_dll);
            {
                let mut out = std::fs::File::create(&tmp_dll)?;
                std::io::copy(&mut entry, &mut out)?;
                out.flush()?;
            }
            if dest_dll.exists() {
                let _ = std::fs::remove_file(&dest_dll);
            }
            std::fs::rename(&tmp_dll, &dest_dll)?;
            extracted.push(dest_dll);
        }

        if extracted.is_empty() {
            return Err(BlurError::Subprocess(format!(
                "archive {} contained no matching DLLs",
                archive_path.display()
            )));
        }
        Ok(extracted)
    }

    /// Download and SHA-256-verify the on-demand ORT GPU + CUDA 12 / cuDNN 9 / TensorRT 10 pack into `ort_gpu_dir`.
    pub async fn install_gpu_runtime_pack(
        runtime_root: &Path,
        ort_gpu_dir: &Path,
        svfi_dir: Option<&Path>,
        manifest: &RuntimeManifest,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(RuntimeInstallProgress),
    ) -> Result<RuntimeInstallStatus, BlurError> {
        let client = reqwest::Client::builder()
            .user_agent("x1t-hub")
            .build()
            .map_err(|e| BlurError::Subprocess(format!("failed to create HTTP client: {e}")))?;

        let downloads_dir = runtime_root.join("downloads");
        std::fs::create_dir_all(&downloads_dir)?;
        std::fs::create_dir_all(ort_gpu_dir)?;

        for comp in manifest.gpu_pack_components {
            if cancel.load(Ordering::SeqCst) {
                return Err(BlurError::Cancelled);
            }
            if ort_gpu_dir.join(comp.marker_dll).is_file() {
                on_progress(RuntimeInstallProgress {
                    component: comp.id.to_string(),
                    stage: "cached".to_string(),
                    downloaded_bytes: 0,
                    total_bytes: 0,
                    percent: 100.0,
                    message: format!("{} already installed", comp.label),
                });
                continue;
            }

            let archive_path = downloads_dir.join(comp.filename);
            download_and_verify(
                &client,
                comp.url,
                comp.sha256,
                &archive_path,
                comp.id,
                cancel,
                &mut on_progress,
            )
            .await?;

            on_progress(RuntimeInstallProgress {
                component: comp.id.to_string(),
                stage: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: 100.0,
                message: format!("Extracting {} DLLs...", comp.label),
            });

            extract_matching_dlls_from_zip(&archive_path, comp.dll_prefixes, ort_gpu_dir)?;
            let _ = std::fs::remove_file(&archive_path);
        }

        on_progress(RuntimeInstallProgress {
            component: "gpu-pack".to_string(),
            stage: "done".to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 100.0,
            message: "CUDA 12 / TensorRT FP16 GPU Pack ready".to_string(),
        });

        Ok(inspect_runtime_status_in(
            runtime_root,
            &vs_plugins_dir(),
            svfi_dir,
        ))
    }

    /// Ensure DirectML `onnxruntime.dll` and a default RIFE `.onnx` model are installed under `runtime_root`.
    /// Existing runtimes/models in `~/.x1t-hub/vs-plugins` or `svfi_dir` are reused without re-downloading.
    pub async fn install_default_runtime(
        runtime_root: &Path,
        svfi_dir: Option<&Path>,
        manifest: &RuntimeManifest,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(RuntimeInstallProgress),
    ) -> Result<RuntimeInstallStatus, BlurError> {
        let vs_plugins = vs_plugins_dir();
        let pre = discover_native_runtime_in(runtime_root, &vs_plugins, svfi_dir);

        let client = reqwest::Client::builder()
            .user_agent("x1t-hub")
            .build()
            .map_err(|e| BlurError::Subprocess(format!("failed to create HTTP client: {e}")))?;

        if pre.ort_dll.is_none() {
            let ort_entry = manifest.default_ort_dml().ok_or_else(|| {
                BlurError::InvalidConfig("Manifest missing ort_dml runtime entry".into())
            })?;
            let archive_path = runtime_root.join("downloads").join(ort_entry.filename);
            download_and_verify(
                &client,
                ort_entry.url,
                ort_entry.sha256,
                &archive_path,
                "onnxruntime-directml",
                cancel,
                &mut on_progress,
            )
            .await?;

            on_progress(RuntimeInstallProgress {
                component: "onnxruntime-directml".to_string(),
                stage: "extracting".to_string(),
                downloaded_bytes: 0,
                total_bytes: 0,
                percent: 100.0,
                message: "Extracting onnxruntime.dll...".to_string(),
            });

            let dest_dll = runtime_root.join("ort").join("onnxruntime.dll");
            extract_dll_from_zip(&archive_path, ort_entry.archive_dll_entry, &dest_dll)?;
            let _ = std::fs::remove_file(&archive_path);
        }

        if pre.discovered_models.is_empty() {
            let model_entry = manifest
                .find_model("rife-v4.25-lite", ScaleVariant::Scale10)
                .ok_or_else(|| {
                    BlurError::InvalidConfig("Manifest missing default RIFE model entry".into())
                })?;
            let dest_model = runtime_root.join("models").join(model_entry.filename);
            download_and_verify(
                &client,
                model_entry.url,
                model_entry.sha256,
                &dest_model,
                model_entry.variant,
                cancel,
                &mut on_progress,
            )
            .await?;
        }

        on_progress(RuntimeInstallProgress {
            component: "native-runtime".to_string(),
            stage: "done".to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 100.0,
            message: "Native GPU runtime ready".to_string(),
        });

        Ok(inspect_runtime_status_in(
            runtime_root,
            &vs_plugins,
            svfi_dir,
        ))
    }

    /// Download and SHA-256-verify a specific manifest model variant into `runtime_root/models`.
    pub async fn install_manifest_model(
        runtime_root: &Path,
        variant: &str,
        manifest: &RuntimeManifest,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(RuntimeInstallProgress),
    ) -> Result<RuntimeInstallStatus, BlurError> {
        let norm = variant.trim().to_ascii_lowercase();
        let entry = manifest
            .models
            .iter()
            .find(|m| m.variant == norm)
            .ok_or_else(|| {
                BlurError::InvalidConfig(format!(
                    "No verified manifest download for model '{variant}'; use Manual Local Import instead"
                ))
            })?;

        let client = reqwest::Client::builder()
            .user_agent("x1t-hub")
            .build()
            .map_err(|e| BlurError::Subprocess(format!("failed to create HTTP client: {e}")))?;

        let dest_model = runtime_root.join("models").join(entry.filename);
        download_and_verify(
            &client,
            entry.url,
            entry.sha256,
            &dest_model,
            entry.variant,
            cancel,
            &mut on_progress,
        )
        .await?;

        on_progress(RuntimeInstallProgress {
            component: entry.variant.to_string(),
            stage: "done".to_string(),
            downloaded_bytes: 0,
            total_bytes: 0,
            percent: 100.0,
            message: format!("Installed {}", entry.filename),
        });

        Ok(inspect_runtime_status_in(
            runtime_root,
            &vs_plugins_dir(),
            None,
        ))
    }
}

#[cfg(feature = "native-ort")]
pub use downloader::{
    download_and_verify, extract_dll_from_zip, extract_matching_dlls_from_zip,
    install_default_runtime, install_gpu_runtime_pack, install_manifest_model,
};

#[cfg(all(test, feature = "native-ort"))]
mod tests {
    use super::*;
    use crate::BlurError;
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    fn sha256_hex(data: &[u8]) -> String {
        use std::fmt::Write;
        let digest = Sha256::digest(data);
        let mut s = String::with_capacity(64);
        for b in digest {
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    fn spawn_mock_http_server(payload: Vec<u8>, chunked_delay_ms: u64) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf);
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    payload.len()
                );
                let _ = stream.write_all(header.as_bytes());
                if chunked_delay_ms == 0 {
                    let _ = stream.write_all(&payload);
                } else {
                    for chunk in payload.chunks(4) {
                        if stream.write_all(chunk).is_err() {
                            break;
                        }
                        let _ = stream.flush();
                        std::thread::sleep(Duration::from_millis(chunked_delay_ms));
                    }
                }
            }
        });
        format!("http://{addr}/artifact.bin")
    }

    #[test]
    fn download_and_verify_succeeds_rejects_mismatch_and_handles_cancel() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let base = std::env::temp_dir().join(format!("x1t-blur-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let client = reqwest::Client::new();
        let payload = b"hello-onnx-rife-weights".to_vec();
        let valid_hash = sha256_hex(&payload);

        // 1. Valid download + SHA-256 match
        let url_ok = spawn_mock_http_server(payload.clone(), 0);
        let dest_ok = base.join("ok.onnx");
        let cancel_no = AtomicBool::new(false);
        let mut progress_events = 0usize;
        rt.block_on(download_and_verify(
            &client,
            &url_ok,
            &valid_hash,
            &dest_ok,
            "test-model",
            &cancel_no,
            &mut |_| progress_events += 1,
        ))
        .expect("valid download succeeds");
        assert_eq!(std::fs::read(&dest_ok).unwrap(), payload);
        assert!(!dest_ok.with_extension("tmp").exists());
        assert!(progress_events >= 2);

        // 2. Mismatched SHA-256 deletes .tmp and errors
        let url_bad = spawn_mock_http_server(payload.clone(), 0);
        let dest_bad = base.join("bad.onnx");
        let wrong_hash = "0".repeat(64);
        let err = rt
            .block_on(download_and_verify(
                &client,
                &url_bad,
                &wrong_hash,
                &dest_bad,
                "bad-model",
                &cancel_no,
                &mut |_| {},
            ))
            .unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"));
        assert!(!dest_bad.exists());
        assert!(!dest_bad.with_extension("tmp").exists());

        // 3. Cancellation aborts and cleans up .tmp
        let url_cancel = spawn_mock_http_server(vec![42u8; 64], 20);
        let dest_cancel = base.join("cancel.onnx");
        let cancel_yes = AtomicBool::new(false);
        let err_cancel = rt
            .block_on(download_and_verify(
                &client,
                &url_cancel,
                &valid_hash,
                &dest_cancel,
                "cancel-model",
                &cancel_yes,
                &mut |p| {
                    if p.downloaded_bytes > 0 {
                        cancel_yes.store(true, Ordering::SeqCst);
                    }
                },
            ))
            .unwrap_err();
        assert!(matches!(err_cancel, BlurError::Cancelled));
        assert!(!dest_cancel.exists());
        assert!(!dest_cancel.with_extension("tmp").exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn extract_dll_from_zip_extracts_nested_onnxruntime_dll() {
        let base = std::env::temp_dir().join(format!("x1t-blur-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let zip_path = base.join("ort.nupkg");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("runtimes/win-x64/native/onnxruntime.dll", opts)
                .unwrap();
            zw.write_all(b"MZ-ORT-DLL").unwrap();
            zw.finish().unwrap();
        }

        let out_dll = base.join("ort").join("onnxruntime.dll");
        extract_dll_from_zip(
            &zip_path,
            "runtimes/win-x64/native/onnxruntime.dll",
            &out_dll,
        )
        .expect("extract dll");
        assert_eq!(std::fs::read(&out_dll).unwrap(), b"MZ-ORT-DLL");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn extract_matching_dlls_from_zip_extracts_filtered_dlls_flat() {
        let base =
            std::env::temp_dir().join(format!("x1t-blur-gpu-zip-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let zip_path = base.join("cu12.whl");
        {
            let file = std::fs::File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("nvidia/cuda_runtime/bin/cudart64_12.dll", opts)
                .unwrap();
            zw.write_all(b"CUDART12").unwrap();
            zw.start_file("nvidia/cuda_runtime/include/cuda.h", opts)
                .unwrap();
            zw.write_all(b"HEADER").unwrap();
            zw.start_file("nvidia/cuda_runtime/bin/unrelated.dll", opts)
                .unwrap();
            zw.write_all(b"OTHER").unwrap();
            zw.finish().unwrap();
        }

        let dest = base.join("ort-gpu");
        let extracted =
            extract_matching_dlls_from_zip(&zip_path, &["cudart64_12"], &dest).expect("extract");
        assert_eq!(extracted.len(), 1);
        assert_eq!(
            std::fs::read(dest.join("cudart64_12.dll")).unwrap(),
            b"CUDART12"
        );
        assert!(!dest.join("cuda.h").exists());
        assert!(!dest.join("unrelated.dll").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}

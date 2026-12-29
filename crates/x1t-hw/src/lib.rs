use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};
use x1t_core::win_job::ChildJob;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const FFMPEG_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl GpuVendor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nvidia => "NVIDIA",
            Self::Amd => "AMD",
            Self::Intel => "Intel",
            Self::Other => "Other",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub vendor: GpuVendor,
    pub vram_total_mb: Option<u64>,
    pub vram_free_mb: Option<u64>,
    pub driver_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfmpegEncoderCaps {
    pub h264_nvenc: bool,
    pub hevc_nvenc: bool,
    pub av1_nvenc: bool,
    pub h264_qsv: bool,
    pub hevc_qsv: bool,
    pub h264_amf: bool,
    pub hevc_amf: bool,
    pub libx264: bool,
    pub libx265: bool,
    pub libsvtav1: bool,
    pub libaom_av1: bool,
    pub libwebp: bool,
    pub libwebp_anim: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfmpegFilterCaps {
    pub libplacebo: bool,
    pub zscale: bool,
    pub tonemap: bool,
    pub palettegen: bool,
    pub paletteuse: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfmpegMuxerCaps {
    pub avif: bool,
    pub webp: bool,
    pub gif: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfmpegCapabilities {
    pub available: bool,
    pub version: Option<String>,
    pub encoders: FfmpegEncoderCaps,
    pub filters: FfmpegFilterCaps,
    pub muxers: FfmpegMuxerCaps,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os_version: String,
    pub cpu_model: String,
    pub logical_cores: usize,
    pub total_ram_mb: u64,
    pub gpus: Vec<GpuAdapterInfo>,
    pub ffmpeg: FfmpegCapabilities,
    pub gifski_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    ffmpeg_path: Option<PathBuf>,
    custom_gifski_path: Option<String>,
}

fn hw_cache() -> &'static RwLock<HashMap<CacheKey, HardwareProfile>> {
    static CACHE: OnceLock<RwLock<HashMap<CacheKey, HardwareProfile>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn probe_hardware(
    ffmpeg_path: Option<&Path>,
    custom_gifski_path: Option<&str>,
    force_refresh: bool,
) -> HardwareProfile {
    let key = CacheKey {
        ffmpeg_path: ffmpeg_path.map(Path::to_path_buf),
        custom_gifski_path: custom_gifski_path
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    };

    if !force_refresh {
        if let Some(cached) = hw_cache()
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .cloned()
        {
            return cached;
        }
    }

    let profile = probe_hardware_uncached(ffmpeg_path, key.custom_gifski_path.as_deref());
    hw_cache()
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, profile.clone());
    profile
}

pub fn probe_ffmpeg_caps_cached(
    ffmpeg_path: Option<&Path>,
    force_refresh: bool,
) -> FfmpegCapabilities {
    probe_hardware(ffmpeg_path, None, force_refresh).ffmpeg
}

fn probe_hardware_uncached(
    ffmpeg_path: Option<&Path>,
    custom_gifski_path: Option<&str>,
) -> HardwareProfile {
    let (os_version, cpu_model, total_ram_mb) = probe_system_info();
    let logical_cores = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);

    let gpus = probe_gpus();
    let resolved_ff = ffmpeg_path
        .map(Path::to_path_buf)
        .filter(|p| p.is_file())
        .or_else(|| {
            find_in_path(if cfg!(windows) {
                "ffmpeg.exe"
            } else {
                "ffmpeg"
            })
        });
    let ffmpeg = match resolved_ff.as_deref() {
        Some(path) => probe_ffmpeg_capabilities(path),
        None => FfmpegCapabilities::default(),
    };
    let gifski_path = detect_gifski(custom_gifski_path).map(|p| p.to_string_lossy().into_owned());

    HardwareProfile {
        os_version,
        cpu_model,
        logical_cores,
        total_ram_mb,
        gpus,
        ffmpeg,
        gifski_path,
    }
}

const MAX_CMD_OUTPUT_BYTES: usize = 256 * 1024;

fn read_capped<R: Read>(mut reader: R, limit: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    let _ = reader.by_ref().take(limit as u64).read_to_end(&mut buf);
    let _ = std::io::copy(&mut reader, &mut std::io::sink());
    buf
}

pub fn run_command_with_timeout(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let mut child = cmd.spawn().ok()?;
    let job = ChildJob::new();
    if let Some(ref j) = job {
        let _ = j.assign_pid(child.id());
    }

    let stdout_handle = child
        .stdout
        .take()
        .map(|s| std::thread::spawn(move || read_capped(s, MAX_CMD_OUTPUT_BYTES)));
    let stderr_handle = child.stderr.take().map(|mut s| {
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut s, &mut std::io::sink());
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    if let Some(ref j) = job {
                        j.terminate();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                if let Some(ref j) = job {
                    j.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let _ = stderr_handle.and_then(|h| h.join().ok());

    status.filter(|st| st.success()).map(|_| stdout)
}

pub fn find_in_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

pub fn detect_gifski(custom_path: Option<&str>) -> Option<PathBuf> {
    let candidate = if let Some(raw) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if !p.is_file() {
            return None;
        }
        p
    } else {
        let bin = if cfg!(windows) {
            "gifski.exe"
        } else {
            "gifski"
        };
        find_in_path(bin)?
    };

    // Confirm the binary responds to --version without hanging so arbitrary files are rejected.
    run_command_with_timeout(&candidate, &["--version"], PROBE_TIMEOUT).map(|_| candidate)
}

pub fn probe_ffmpeg_capabilities(ffmpeg: &Path) -> FfmpegCapabilities {
    let version = run_command_with_timeout(ffmpeg, &["-version"], FFMPEG_PROBE_TIMEOUT)
        .and_then(|out| parse_ffmpeg_version(&out));
    let encoders_out =
        run_command_with_timeout(ffmpeg, &["-hide_banner", "-encoders"], FFMPEG_PROBE_TIMEOUT)
            .unwrap_or_default();
    let filters_out =
        run_command_with_timeout(ffmpeg, &["-hide_banner", "-filters"], FFMPEG_PROBE_TIMEOUT)
            .unwrap_or_default();
    let muxers_out =
        run_command_with_timeout(ffmpeg, &["-hide_banner", "-muxers"], FFMPEG_PROBE_TIMEOUT)
            .unwrap_or_default();

    let available = version.is_some() || !encoders_out.is_empty();
    FfmpegCapabilities {
        available,
        version,
        encoders: parse_ffmpeg_encoders(&encoders_out),
        filters: parse_ffmpeg_filters(&filters_out),
        muxers: parse_ffmpeg_muxers(&muxers_out),
    }
}

pub fn parse_ffmpeg_version(raw: &str) -> Option<String> {
    let line = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let rest = line.strip_prefix("ffmpeg version ")?;
    let ver = rest.split_whitespace().next()?;
    Some(ver.to_string())
}

fn listed_names(raw: &str, min_flag_len: usize) -> Vec<&str> {
    let mut names = Vec::new();
    let mut past_sep = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "------" || trimmed == "--" {
            past_sep = true;
            continue;
        }
        if !past_sep {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(flags) = parts.next() else {
            continue;
        };
        if flags.len() < min_flag_len {
            continue;
        }
        if let Some(name) = parts.next() {
            names.push(name);
        }
    }
    names
}

pub fn parse_ffmpeg_encoders(raw: &str) -> FfmpegEncoderCaps {
    let mut caps = FfmpegEncoderCaps::default();
    for name in listed_names(raw, 4) {
        match name {
            "h264_nvenc" => caps.h264_nvenc = true,
            "hevc_nvenc" => caps.hevc_nvenc = true,
            "av1_nvenc" => caps.av1_nvenc = true,
            "h264_qsv" => caps.h264_qsv = true,
            "hevc_qsv" => caps.hevc_qsv = true,
            "h264_amf" => caps.h264_amf = true,
            "hevc_amf" => caps.hevc_amf = true,
            "libx264" => caps.libx264 = true,
            "libx265" => caps.libx265 = true,
            "libsvtav1" => caps.libsvtav1 = true,
            "libaom-av1" => caps.libaom_av1 = true,
            "libwebp" => caps.libwebp = true,
            "libwebp_anim" => caps.libwebp_anim = true,
            _ => {}
        }
    }
    caps
}

pub fn parse_ffmpeg_filters(raw: &str) -> FfmpegFilterCaps {
    let mut caps = FfmpegFilterCaps::default();
    for name in listed_names(raw, 2) {
        match name {
            "libplacebo" => caps.libplacebo = true,
            "zscale" => caps.zscale = true,
            "tonemap" => caps.tonemap = true,
            "palettegen" => caps.palettegen = true,
            "paletteuse" => caps.paletteuse = true,
            _ => {}
        }
    }
    caps
}

pub fn parse_ffmpeg_muxers(raw: &str) -> FfmpegMuxerCaps {
    let mut caps = FfmpegMuxerCaps::default();
    for line in raw.lines() {
        let trimmed = line.trim();
        let mut parts = trimmed.split_whitespace();
        let Some(flags) = parts.next() else {
            continue;
        };
        if !flags.contains('E') || flags.len() > 2 {
            continue;
        }
        let Some(name) = parts.next() else {
            continue;
        };
        match name {
            "avif" => caps.avif = true,
            "webp" => caps.webp = true,
            "gif" => caps.gif = true,
            _ => {}
        }
    }
    caps
}

pub fn infer_gpu_vendor(name: &str, hardware_id: Option<&str>) -> GpuVendor {
    let id_upper = hardware_id.unwrap_or("").to_ascii_uppercase();
    if id_upper.contains("VEN_10DE") {
        return GpuVendor::Nvidia;
    }
    if id_upper.contains("VEN_1002") || id_upper.contains("VEN_1022") {
        return GpuVendor::Amd;
    }
    if id_upper.contains("VEN_8086") {
        return GpuVendor::Intel;
    }

    let n = name.to_ascii_lowercase();
    if n.contains("nvidia") || n.contains("geforce") || n.contains("rtx") || n.contains("gtx") {
        GpuVendor::Nvidia
    } else if n.contains("amd") || n.contains("radeon") {
        GpuVendor::Amd
    } else if n.contains("intel") || n.contains("arc") || n.contains("iris") || n.contains("uhd") {
        GpuVendor::Intel
    } else {
        GpuVendor::Other
    }
}

pub fn parse_nvidia_smi_gpus(raw: &str) -> Vec<GpuAdapterInfo> {
    let mut out = Vec::new();
    for line in raw.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let parts: Vec<&str> = line.split(',').map(str::trim).collect();
        if parts.len() < 4 {
            continue;
        }
        let name = parts[0].to_string();
        if name.is_empty() {
            continue;
        }
        let vram_total_mb = parts[1].parse::<u64>().ok();
        let vram_free_mb = parts[2].parse::<u64>().ok();
        let driver_version = if parts[3].is_empty() || parts[3].eq_ignore_ascii_case("N/A") {
            None
        } else {
            Some(parts[3].to_string())
        };
        out.push(GpuAdapterInfo {
            name,
            vendor: GpuVendor::Nvidia,
            vram_total_mb,
            vram_free_mb,
            driver_version,
        });
    }
    out
}

fn probe_gpus() -> Vec<GpuAdapterInfo> {
    let mut adapters = probe_registry_gpus();

    if let Some(nvidia_smi) = find_in_path(if cfg!(windows) {
        "nvidia-smi.exe"
    } else {
        "nvidia-smi"
    }) {
        if let Some(raw) = run_command_with_timeout(
            &nvidia_smi,
            &[
                "--query-gpu=name,memory.total,memory.free,driver_version",
                "--format=csv,noheader,nounits",
            ],
            PROBE_TIMEOUT,
        ) {
            let smi_gpus = parse_nvidia_smi_gpus(&raw);
            for smi in smi_gpus {
                if let Some(existing) = adapters.iter_mut().find(|g| {
                    g.vendor == GpuVendor::Nvidia
                        && (g.name.eq_ignore_ascii_case(&smi.name)
                            || g.name.contains(&smi.name)
                            || smi.name.contains(&g.name))
                }) {
                    if smi.vram_total_mb.is_some() {
                        existing.vram_total_mb = smi.vram_total_mb;
                    }
                    existing.vram_free_mb = smi.vram_free_mb;
                    if smi.driver_version.is_some() {
                        existing.driver_version = smi.driver_version;
                    }
                } else {
                    adapters.push(smi);
                }
            }
        }
    }

    adapters
}

/// Renders a privacy-safe Markdown table suitable for GitHub Issues (omits usernames and file paths).
pub fn render_diagnostics_markdown(profile: &HardwareProfile) -> String {
    let yes_no = |b: bool| if b { "yes" } else { "no" };
    let mut md = String::new();
    md.push_str("### X1T Hub Hardware & FFmpeg Diagnostics\n\n");
    md.push_str("| Component | Value |\n");
    md.push_str("| :--- | :--- |\n");
    md.push_str(&format!("| OS | {} |\n", profile.os_version));
    md.push_str(&format!(
        "| CPU | {} ({} logical cores) |\n",
        profile.cpu_model, profile.logical_cores
    ));
    md.push_str(&format!("| RAM | {} MB |\n", profile.total_ram_mb));
    if profile.gpus.is_empty() {
        md.push_str("| GPU | None detected |\n");
    } else {
        for (i, gpu) in profile.gpus.iter().enumerate() {
            let vram = match (gpu.vram_total_mb, gpu.vram_free_mb) {
                (Some(total), Some(free)) => format!("{total} MB total / {free} MB free"),
                (Some(total), None) => format!("{total} MB total"),
                _ => "unknown VRAM".to_string(),
            };
            let driver = gpu
                .driver_version
                .as_deref()
                .map(|d| format!(", driver {d}"))
                .unwrap_or_default();
            md.push_str(&format!(
                "| GPU {} | {} ({}, {}{}) |\n",
                i,
                gpu.name,
                gpu.vendor.as_str(),
                vram,
                driver
            ));
        }
    }
    let ff_status = if profile.ffmpeg.available {
        profile
            .ffmpeg
            .version
            .as_deref()
            .unwrap_or("available (unknown version)")
    } else {
        "missing"
    };
    md.push_str(&format!("| FFmpeg | {} |\n", ff_status));
    md.push_str(&format!(
        "| gifski sidecar | {} |\n\n",
        if profile.gifski_path.is_some() {
            "detected (external)"
        } else {
            "not configured"
        }
    ));

    let enc = &profile.ffmpeg.encoders;
    md.push_str("#### FFmpeg Encoders\n\n");
    md.push_str("| Encoder | Available |\n| :--- | :--- |\n");
    for (name, ok) in [
        ("h264_nvenc", enc.h264_nvenc),
        ("hevc_nvenc", enc.hevc_nvenc),
        ("av1_nvenc", enc.av1_nvenc),
        ("h264_qsv", enc.h264_qsv),
        ("hevc_qsv", enc.hevc_qsv),
        ("h264_amf", enc.h264_amf),
        ("hevc_amf", enc.hevc_amf),
        ("libx264", enc.libx264),
        ("libx265", enc.libx265),
        ("libsvtav1", enc.libsvtav1),
        ("libaom-av1", enc.libaom_av1),
        ("libwebp", enc.libwebp),
        ("libwebp_anim", enc.libwebp_anim),
    ] {
        md.push_str(&format!("| `{name}` | {} |\n", yes_no(ok)));
    }

    let flt = &profile.ffmpeg.filters;
    md.push_str("\n#### FFmpeg Filters & Muxers\n\n");
    md.push_str("| Capability | Type | Available |\n| :--- | :--- | :--- |\n");
    for (name, kind, ok) in [
        ("libplacebo", "filter", flt.libplacebo),
        ("zscale", "filter", flt.zscale),
        ("tonemap", "filter", flt.tonemap),
        ("palettegen", "filter", flt.palettegen),
        ("paletteuse", "filter", flt.paletteuse),
        ("avif", "muxer", profile.ffmpeg.muxers.avif),
        ("webp", "muxer", profile.ffmpeg.muxers.webp),
        ("gif", "muxer", profile.ffmpeg.muxers.gif),
    ] {
        md.push_str(&format!("| `{name}` | {kind} | {} |\n", yes_no(ok)));
    }
    md
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn reg_read_string(
    root: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
) -> Option<String> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let subkey_w = to_wide_null(subkey);
    let val_w = to_wide_null(value_name);
    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: Valid null-terminated wide string and output handle pointer.
    if unsafe { RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return None;
    }

    let mut reg_type: u32 = 0;
    let mut size: u32 = 0;
    // SAFETY: Query required buffer size first.
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != 0 || size == 0 || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
        // SAFETY: `hkey` was opened above.
        unsafe { RegCloseKey(hkey) };
        return None;
    }

    let mut buf: Vec<u16> = vec![0; (size as usize).div_ceil(2)];
    let mut byte_len = (buf.len() * 2) as u32;
    // SAFETY: Buffer matches `byte_len`.
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            buf.as_mut_ptr().cast(),
            &mut byte_len,
        )
    };
    // SAFETY: `hkey` was opened above.
    unsafe { RegCloseKey(hkey) };
    if rc != 0 {
        return None;
    }
    let words = (byte_len as usize) / 2;
    let slice = &buf[..words.min(buf.len())];
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let text = String::from_utf16_lossy(&slice[..end]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

#[cfg(windows)]
fn reg_read_u64(
    root: windows_sys::Win32::System::Registry::HKEY,
    subkey: &str,
    value_name: &str,
) -> Option<u64> {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_BINARY, REG_DWORD,
        REG_QWORD,
    };

    let subkey_w = to_wide_null(subkey);
    let val_w = to_wide_null(value_name);
    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: Valid null-terminated wide strings.
    if unsafe { RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) } != 0 {
        return None;
    }

    let mut reg_type: u32 = 0;
    let mut buf = [0u8; 8];
    let mut byte_len = buf.len() as u32;
    // SAFETY: Output buffer is 8 bytes matching `byte_len`.
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null(),
            &mut reg_type,
            buf.as_mut_ptr(),
            &mut byte_len,
        )
    };
    // SAFETY: `hkey` was opened above.
    unsafe { RegCloseKey(hkey) };
    if rc != 0 {
        return None;
    }

    match (reg_type, byte_len) {
        (REG_QWORD, 8) | (REG_BINARY, 8) => Some(u64::from_le_bytes(buf)),
        (REG_DWORD, 4) | (REG_BINARY, 4) => {
            Some(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as u64)
        }
        _ => None,
    }
}

#[cfg(windows)]
fn probe_system_info() -> (String, String, u64) {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let product = reg_read_string(HKEY_LOCAL_MACHINE, nt, "ProductName")
        .unwrap_or_else(|| "Windows".to_string());
    let build_num = reg_read_string(HKEY_LOCAL_MACHINE, nt, "CurrentBuildNumber")
        .and_then(|s| s.parse::<u32>().ok());
    let display_ver = reg_read_string(HKEY_LOCAL_MACHINE, nt, "DisplayVersion");
    // Registry ProductName still reports "Windows 10" on Windows 11 builds >= 22000.
    let fixed_product = match build_num {
        Some(b) if b >= 22000 => product.replace("Windows 10", "Windows 11"),
        _ => product,
    };
    let os_version = match (display_ver, build_num) {
        (Some(ver), Some(b)) => format!("{fixed_product} {ver} (Build {b})"),
        (None, Some(b)) => format!("{fixed_product} (Build {b})"),
        (Some(ver), None) => format!("{fixed_product} {ver}"),
        (None, None) => fixed_product,
    };

    let cpu_model = reg_read_string(
        HKEY_LOCAL_MACHINE,
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .unwrap_or_else(|| std::env::consts::ARCH.to_string());

    // SAFETY: MEMORYSTATUSEX is a POD Win32 struct; dwLength must be set to its byte size.
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `mem.dwLength` is initialized to the struct size per Win32 docs.
    let total_ram_mb = if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        mem.ullTotalPhys / (1024 * 1024)
    } else {
        0
    };

    (os_version, cpu_model, total_ram_mb)
}

#[cfg(not(windows))]
fn probe_system_info() -> (String, String, u64) {
    (
        std::env::consts::OS.to_string(),
        std::env::consts::ARCH.to_string(),
        0,
    )
}

#[cfg(windows)]
fn probe_registry_gpus() -> Vec<GpuAdapterInfo> {
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;

    const DISPLAY_CLASS: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut gpus = Vec::new();
    for idx in 0..16u32 {
        let subkey = format!("{DISPLAY_CLASS}\\{idx:04}");
        let Some(name) = reg_read_string(HKEY_LOCAL_MACHINE, &subkey, "DriverDesc") else {
            continue;
        };
        let hw_id = reg_read_string(HKEY_LOCAL_MACHINE, &subkey, "MatchingDeviceId");
        let vendor = infer_gpu_vendor(&name, hw_id.as_deref());
        let driver_version = reg_read_string(HKEY_LOCAL_MACHINE, &subkey, "DriverVersion");
        let vram_bytes = reg_read_u64(
            HKEY_LOCAL_MACHINE,
            &subkey,
            "HardwareInformation.qwMemorySize",
        )
        .or_else(|| {
            reg_read_u64(
                HKEY_LOCAL_MACHINE,
                &subkey,
                "HardwareInformation.MemorySize",
            )
        });
        let vram_total_mb = vram_bytes.map(|b| b / (1024 * 1024)).filter(|&mb| mb > 0);
        // Skip duplicate virtual adapters with identical name and no VRAM when real GPUs exist.
        if !gpus.iter().any(|g: &GpuAdapterInfo| g.name == name) {
            gpus.push(GpuAdapterInfo {
                name,
                vendor,
                vram_total_mb,
                vram_free_mb: None,
                driver_version,
            });
        }
    }
    gpus
}

#[cfg(not(windows))]
fn probe_registry_gpus() -> Vec<GpuAdapterInfo> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ffmpeg_version_encoders_filters_muxers() {
        let ver_raw = "ffmpeg version 9.1-essentials_build-www.gyan.dev Copyright (c) 2000-2026\nbuilt with gcc 16.2.0";
        assert_eq!(
            parse_ffmpeg_version(ver_raw).as_deref(),
            Some("9.1-essentials_build-www.gyan.dev")
        );

        let enc_raw = "\
Encoders:
 V..... = Video
 ------
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder (codec h264)
 V....D libx264              libx264 H.264
 V....D libaom-av1           libaom AV1
 V....D libwebp              libwebp WebP image
 V....D libwebp_anim         libwebp WebP image
";
        let enc = parse_ffmpeg_encoders(enc_raw);
        assert!(enc.h264_nvenc);
        assert!(enc.libx264);
        assert!(enc.libaom_av1);
        assert!(enc.libwebp);
        assert!(enc.libwebp_anim);
        assert!(!enc.libsvtav1);
        assert!(!enc.h264_qsv);

        let flt_raw = "\
Filters:
 T.. = Timeline support
 ------
 .. libplacebo        V->V apply HDR tone mapping
 .S zscale            V->V Apply resizing
 .S tonemap           V->V Conversion to/from different dynamic ranges.
 .. palettegen        V->V Find optimal palette
 .. paletteuse        VV->V Apply palette
";
        let flt = parse_ffmpeg_filters(flt_raw);
        assert!(flt.libplacebo);
        assert!(flt.zscale);
        assert!(flt.tonemap);
        assert!(flt.palettegen);
        assert!(flt.paletteuse);

        let mux_raw = "\
File formats:
 E  = Muxing supported
 --
  E  avif            AVIF
  E  gif             GIF
  E  webp            WebP
  D  avi             AVI
";
        let mux = parse_ffmpeg_muxers(mux_raw);
        assert!(mux.avif);
        assert!(mux.gif);
        assert!(mux.webp);
    }

    #[test]
    fn parse_nvidia_smi_and_vendor_inference() {
        let gpus = parse_nvidia_smi_gpus("NVIDIA GeForce RTX 4060, 8188, 7012, 566.36\n");
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].vendor, GpuVendor::Nvidia);
        assert_eq!(gpus[0].vram_total_mb, Some(8188));
        assert_eq!(gpus[0].vram_free_mb, Some(7012));
        assert_eq!(gpus[0].driver_version.as_deref(), Some("566.36"));

        assert_eq!(
            infer_gpu_vendor("Display", Some("PCI\\VEN_1002&DEV_744C")),
            GpuVendor::Amd
        );
        assert_eq!(
            infer_gpu_vendor("Display", Some("PCI\\VEN_8086&DEV_56A0")),
            GpuVendor::Intel
        );
        assert_eq!(infer_gpu_vendor("Unknown Device", None), GpuVendor::Other);
    }

    #[test]
    fn diagnostics_markdown_redacts_paths_and_usernames() {
        let profile = HardwareProfile {
            os_version: "Windows 11 Pro 24H2 (Build 26100)".into(),
            cpu_model: "AMD Ryzen 7 7800X3D".into(),
            logical_cores: 16,
            total_ram_mb: 32768,
            gpus: vec![GpuAdapterInfo {
                name: "NVIDIA GeForce RTX 4060".into(),
                vendor: GpuVendor::Nvidia,
                vram_total_mb: Some(8188),
                vram_free_mb: Some(6400),
                driver_version: Some("566.36".into()),
            }],
            ffmpeg: FfmpegCapabilities {
                available: true,
                version: Some("9.1".into()),
                encoders: FfmpegEncoderCaps {
                    h264_nvenc: true,
                    libx264: true,
                    ..Default::default()
                },
                filters: FfmpegFilterCaps {
                    zscale: true,
                    tonemap: true,
                    ..Default::default()
                },
                muxers: FfmpegMuxerCaps {
                    avif: true,
                    webp: true,
                    gif: true,
                },
            },
            gifski_path: Some(r"C:\Users\secret_user\bin\gifski.exe".into()),
        };

        let md = render_diagnostics_markdown(&profile);
        assert!(md.contains("RTX 4060"));
        assert!(md.contains("`libplacebo` | filter | no"));
        assert!(md.contains("`avif` | muxer | yes"));
        assert!(md.contains("detected (external)"));
        assert!(!md.contains("secret_user"));
        assert!(!md.contains(r"C:\Users"));
    }

    #[test]
    fn read_capped_retains_prefix_and_drains_remaining_bytes() {
        let mut payload = vec![b'a'; 100];
        payload.extend(std::iter::repeat_n(b'b', 50));
        let mut cursor = std::io::Cursor::new(payload);
        let retained = read_capped(&mut cursor, 64);
        assert_eq!(retained.len(), 64);
        assert!(retained.iter().all(|&b| b == b'a'));
        assert_eq!(cursor.position(), 150);
    }
}

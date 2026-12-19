use crate::settings::ScaleVariant;
use crate::BlurError;
use half::f16;
use rayon::prelude::*;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Abstraction over frame interpolation backends (ONNX Runtime RIFE in production, mock in tests).
pub trait FrameInterpolator: Send {
    fn interpolate(
        &mut self,
        img0_rgb24: &[u8],
        img1_rgb24: &[u8],
        width: usize,
        height: usize,
        tau: f32,
        out_rgb_f32: &mut [f32],
    ) -> Result<(), BlurError>;
}

/// Discovered native ONNX Runtime libraries and local model directories on the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeRuntimeDiscovery {
    pub ort_dll: Option<PathBuf>,
    pub cuda_dir: Option<PathBuf>,
    pub trt_dir: Option<PathBuf>,
    pub models_dir: PathBuf,
    pub model_search_dirs: Vec<PathBuf>,
    pub discovered_models: Vec<String>,
    pub available_backends: Vec<String>,
}

fn home_x1t_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".x1t-hub")
}

/// Managed runtime root (`~/.x1t-hub/runtime/blur`).
pub fn managed_blur_runtime_dir() -> PathBuf {
    home_x1t_dir().join("runtime").join("blur")
}

/// On-demand ORT GPU + CUDA 12 / cuDNN 9 / TensorRT 10 DLL directory (`~/.x1t-hub/ort-gpu`).
pub fn managed_ort_gpu_dir() -> PathBuf {
    home_x1t_dir().join("ort-gpu")
}

/// Compute a per-model, per-resolution TensorRT cache directory (`<base>/<sanitized_stem>_<w>x<h>`).
pub fn trt_cache_subdir(
    base_cache_dir: &Path,
    model_path: &Path,
    width: usize,
    height: usize,
) -> PathBuf {
    let raw_stem = model_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("rife");
    let sanitized: String = raw_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    base_cache_dir.join(format!("{sanitized}_{width}x{height}"))
}

/// Existing vs-mlrt plugins root (`~/.x1t-hub/vs-plugins`).
pub fn vs_plugins_dir() -> PathBuf {
    home_x1t_dir().join("vs-plugins")
}

fn ort_dll_filename() -> &'static str {
    if cfg!(windows) {
        "onnxruntime.dll"
    } else if cfg!(target_os = "macos") {
        "libonnxruntime.dylib"
    } else {
        "libonnxruntime.so"
    }
}

fn collect_rife_onnx_models(search_dirs: &[PathBuf]) -> Vec<String> {
    let mut found = Vec::new();
    for dir in search_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".onnx")
                && lower.contains("rife")
                && !found.iter().any(|x| x == name)
            {
                found.push(name.to_string());
            }
        }
    }
    found.sort();
    found
}

/// Discover `onnxruntime.dll`, local CUDA/TensorRT DLLs, and RIFE `.onnx` models
/// across `~/.x1t-hub/ort-gpu`, `~/.x1t-hub/runtime/blur`, `~/.x1t-hub/vs-plugins`, local Steam SVFI, and `CUDA_PATH`.
pub fn discover_native_runtime_with_gpu_in(
    ort_gpu_dir: &Path,
    runtime_root: &Path,
    vs_plugins: &Path,
    svfi_dir: Option<&Path>,
) -> NativeRuntimeDiscovery {
    let models_dir = runtime_root.join("models");
    let dll_name = ort_dll_filename();

    let mut ort_candidates = Vec::new();
    if ort_gpu_dir.join("onnxruntime_providers_cuda.dll").is_file()
        && ort_gpu_dir.join("cufft64_11.dll").is_file()
    {
        ort_candidates.push(ort_gpu_dir.join(dll_name));
    }
    ort_candidates.extend([
        runtime_root.join("ort").join(dll_name),
        runtime_root.join(dll_name),
        vs_plugins.join(dll_name),
        vs_plugins.join("vsmlrt-dml").join(dll_name),
        vs_plugins.join("vsmlrt-cuda").join(dll_name),
        vs_plugins.join("vsmlrt-ov").join(dll_name),
    ]);

    let mut cuda_dir: Option<PathBuf> = None;
    let mut trt_dir: Option<PathBuf> = None;

    if ort_gpu_dir.join("cudart64_12.dll").is_file() {
        cuda_dir = Some(ort_gpu_dir.to_path_buf());
    }
    if ort_gpu_dir.join("nvinfer_10.dll").is_file() {
        trt_dir = Some(ort_gpu_dir.to_path_buf());
    }

    for sub in ["vsmlrt-cuda", "vsmlrt-trt", ""] {
        let dir = if sub.is_empty() {
            vs_plugins.to_path_buf()
        } else {
            vs_plugins.join(sub)
        };
        if dir.is_dir() {
            if trt_dir.is_none()
                && (dir.join("nvinfer.dll").is_file() || dir.join("nvinfer_10.dll").is_file())
            {
                trt_dir = Some(dir.clone());
            }
            if cuda_dir.is_none()
                && (dir.join("cudart64_12.dll").is_file() || dir.join("cublas64_12.dll").is_file())
            {
                cuda_dir = Some(dir);
            }
        }
    }

    if let Some(svfi) = svfi_dir {
        ort_candidates.push(svfi.join("onnxruntime").join("capi").join(dll_name));
        ort_candidates.push(svfi.join("onnxruntime").join(dll_name));
        ort_candidates.push(svfi.join(dll_name));
        let svfi_trt = svfi.join("tensorrt");
        if svfi_trt.is_dir() && trt_dir.is_none() {
            trt_dir = Some(svfi_trt);
        }
        let svfi_torch_lib = svfi.join("torch").join("lib");
        if svfi_torch_lib.is_dir() && cuda_dir.is_none() {
            cuda_dir = Some(svfi_torch_lib);
        }
    }

    if let Some(cuda_path) = std::env::var_os("CUDA_PATH").map(PathBuf::from) {
        let bin = cuda_path.join("bin");
        if bin.is_dir() && cuda_dir.is_none() {
            cuda_dir = Some(bin);
        }
    }
    if let Some(trt_path) = std::env::var_os("TENSORRT_PATH").map(PathBuf::from) {
        let lib = trt_path.join("lib");
        if lib.is_dir() && trt_dir.is_none() {
            trt_dir = Some(lib);
        }
    }

    let ort_dll = ort_candidates.into_iter().find(|p| p.is_file());

    let mut available_backends = Vec::new();
    if let Some(ref dll) = ort_dll {
        let parent = dll.parent().unwrap_or_else(|| Path::new("."));
        let is_ort_gpu_dir = parent == ort_gpu_dir;
        let has_trt_libs = parent.join("nvinfer_10.dll").is_file()
            || parent.join("nvinfer.dll").is_file()
            || trt_dir.is_some();
        let has_cuda_libs = if is_ort_gpu_dir {
            parent.join("cudart64_12.dll").is_file() && parent.join("cufft64_11.dll").is_file()
        } else {
            parent.join("cudart64_12.dll").is_file() || cuda_dir.is_some()
        };
        if parent.join("onnxruntime_providers_tensorrt.dll").is_file() && has_trt_libs {
            available_backends.push("trt".to_string());
        }
        if parent.join("onnxruntime_providers_cuda.dll").is_file() && has_cuda_libs {
            available_backends.push("cuda".to_string());
        }
        if parent.join("onnxruntime_providers_openvino.dll").is_file() {
            available_backends.push("ov_gpu".to_string());
        }
        if parent.join("DirectML.dll").is_file()
            || (cfg!(windows) && Path::new(r"C:\Windows\System32\DirectML.dll").is_file())
        {
            available_backends.push("ort_dml".to_string());
        }
    }

    let model_search_dirs = vec![
        models_dir.clone(),
        vs_plugins.join("models").join("rife"),
        vs_plugins.join("models"),
        vs_plugins.to_path_buf(),
    ];
    let discovered_models = collect_rife_onnx_models(&model_search_dirs);

    NativeRuntimeDiscovery {
        ort_dll,
        cuda_dir,
        trt_dir,
        models_dir,
        model_search_dirs,
        discovered_models,
        available_backends,
    }
}

pub fn discover_native_runtime_in(
    runtime_root: &Path,
    vs_plugins: &Path,
    svfi_dir: Option<&Path>,
) -> NativeRuntimeDiscovery {
    discover_native_runtime_with_gpu_in(&managed_ort_gpu_dir(), runtime_root, vs_plugins, svfi_dir)
}

/// Discover native ONNX Runtime libraries and models using default `~/.x1t-hub` locations.
pub fn discover_native_runtime(svfi_dir: Option<&Path>) -> NativeRuntimeDiscovery {
    discover_native_runtime_in(&managed_blur_runtime_dir(), &vs_plugins_dir(), svfi_dir)
}

/// Resolve an `.onnx` RIFE model matching `variant` and `ScaleVariant` across multiple search directories.
pub fn resolve_onnx_model_path_in_dirs(
    search_dirs: &[PathBuf],
    variant: &str,
    scale: ScaleVariant,
) -> Option<PathBuf> {
    let norm = variant.trim().to_ascii_lowercase().replace('-', "_");
    let compact = norm.replace('.', "");
    let scale_tag = scale.suffix();
    let alt_scale_tag = match scale {
        ScaleVariant::Scale05 => "05x",
        ScaleVariant::Scale10 => "10x",
    };

    let mut candidates = vec![
        format!("{norm}_{scale_tag}.onnx"),
        format!("{norm}_{alt_scale_tag}.onnx"),
        format!("{variant}_{scale_tag}.onnx"),
        format!("{compact}_{scale_tag}.onnx"),
    ];
    if scale == ScaleVariant::Scale10 {
        candidates.push(format!("{norm}.onnx"));
        candidates.push(format!("{compact}.onnx"));
        candidates.push(format!("{}.onnx", norm.replace("_lite", "lite")));
        candidates.push(format!("{}.onnx", compact.replace("_lite", "lite")));
    }

    for dir in search_dirs {
        for name in &candidates {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }

    // Substring fallback (e.g., vs-mlrt `rife_v4.25_lite_ensembleFalse.onnx`)
    for dir in search_dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".onnx")
                && (lower.contains(&norm) || lower.contains(&compact))
                && (scale == ScaleVariant::Scale10 || lower.contains("05"))
            {
                return Some(p);
            }
        }
    }
    None
}

/// Resolve an `.onnx` RIFE model matching `variant` and `ScaleVariant` inside `models_dir`.
pub fn resolve_onnx_model_path(
    models_dir: &Path,
    variant: &str,
    scale: ScaleVariant,
) -> Option<PathBuf> {
    resolve_onnx_model_path_in_dirs(&[models_dir.to_path_buf()], variant, scale)
}

/// Compute dimensions padded up to the next multiple of `align` (64 for RIFE).
#[inline]
pub fn padded_dims(width: usize, height: usize, align: usize) -> (usize, usize) {
    let align = align.max(1);
    let pw = width.div_ceil(align) * align;
    let ph = height.div_ceil(align) * align;
    (pw, ph)
}

fn u8_to_f32_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| (i as f32) * (1.0_f32 / 255.0_f32)))
}

fn u8_to_f16_lut() -> &'static [f16; 256] {
    static LUT: OnceLock<[f16; 256]> = OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| f16::from_f32((i as f32) * (1.0_f32 / 255.0_f32))))
}

#[allow(clippy::too_many_arguments)]
fn pad_rgb24_to_nchw_lut<T: Copy + Send + Sync>(
    src: &[u8],
    width: usize,
    height: usize,
    pw: usize,
    ph: usize,
    dst: &mut Vec<T>,
    zero: T,
    lut: &[T; 256],
) {
    let plane = pw * ph;
    dst.resize(3 * plane, zero);
    let (r_plane, rest) = dst.split_at_mut(plane);
    let (g_plane, b_plane) = rest.split_at_mut(plane);
    let max_y = height.saturating_sub(1);
    let max_x = width.saturating_sub(1);

    r_plane
        .par_chunks_mut(pw)
        .zip(g_plane.par_chunks_mut(pw))
        .zip(b_plane.par_chunks_mut(pw))
        .enumerate()
        .for_each(|(y, ((r_row, g_row), b_row))| {
            let sy = y.min(max_y);
            let src_row = sy * width * 3;
            for x in 0..pw {
                let sx = x.min(max_x);
                let si = src_row + sx * 3;
                r_row[x] = lut[src[si] as usize];
                g_row[x] = lut[src[si + 1] as usize];
                b_row[x] = lut[src[si + 2] as usize];
            }
        });
}

fn crop_nchw_to_hwc_with<T: Copy + Sync>(
    src: &[T],
    width: usize,
    height: usize,
    pw: usize,
    ph: usize,
    dst: &mut [f32],
    to_f32: impl Fn(T) -> f32 + Sync,
) {
    let plane = pw * ph;
    dst[..height * width * 3]
        .par_chunks_mut(width * 3)
        .enumerate()
        .for_each(|(y, dst_row)| {
            let src_row = y * pw;
            for x in 0..width {
                let si = src_row + x;
                let di = x * 3;
                dst_row[di] = to_f32(src[si]);
                dst_row[di + 1] = to_f32(src[plane + si]);
                dst_row[di + 2] = to_f32(src[2 * plane + si]);
            }
        });
}

/// Convert HWC RGB24 (`u8`) to padded NCHW `f32` (`[1, 3, ph, pw]`, `[0.0, 1.0]`) with edge-clamp padding.
pub fn pad_rgb24_to_nchw_f32(
    src: &[u8],
    width: usize,
    height: usize,
    pw: usize,
    ph: usize,
    dst: &mut Vec<f32>,
) {
    pad_rgb24_to_nchw_lut(src, width, height, pw, ph, dst, 0.0, u8_to_f32_lut());
}

/// Convert HWC RGB24 (`u8`) to padded NCHW `f16` (`[1, 3, ph, pw]`, `[0.0, 1.0]`).
pub fn pad_rgb24_to_nchw_f16(
    src: &[u8],
    width: usize,
    height: usize,
    pw: usize,
    ph: usize,
    dst: &mut Vec<f16>,
) {
    pad_rgb24_to_nchw_lut(src, width, height, pw, ph, dst, f16::ZERO, u8_to_f16_lut());
}

/// Crop padded NCHW `f32` (`[1, 3, ph, pw]`) back to unpadded HWC `f32` (`width * height * 3`).
pub fn crop_nchw_f32_to_hwc(
    src: &[f32],
    width: usize,
    height: usize,
    pw: usize,
    ph: usize,
    dst: &mut [f32],
) {
    crop_nchw_to_hwc_with(src, width, height, pw, ph, dst, |v| v);
}

/// Crop padded NCHW `f16` (`[1, 3, ph, pw]`) back to unpadded HWC `f32` (`width * height * 3`).
pub fn crop_nchw_f16_to_hwc(
    src: &[f16],
    width: usize,
    height: usize,
    pw: usize,
    ph: usize,
    dst: &mut [f32],
) {
    crop_nchw_to_hwc_with(src, width, height, pw, ph, dst, f16::to_f32);
}

/// Convert unpadded HWC `f32` (`[0.0, 1.0]`) to RGB24 `u8` in parallel.
pub fn f32_hwc_to_rgb24(src: &[f32], dst: &mut [u8]) {
    dst.par_chunks_mut(4096)
        .zip(src.par_chunks(4096))
        .for_each(|(d_chunk, s_chunk)| {
            for (d, &s) in d_chunk.iter_mut().zip(s_chunk.iter()) {
                *d = (s.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            }
        });
}

/// Maximum recursive/iterative midpoint bisection depth for fixed-0.5 6-channel RIFE models.
pub const MAX_MIDPOINT_BISECTION_DEPTH: usize = 4;

/// Expected tensor shape for an explicit RIFE timestep input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimestepShape {
    Scalar1,
    Scalar1x1,
    Scalar1x1x1x1,
    Spatial,
}

/// Detect the expected timestep tensor shape from ONNX input dimensions.
pub fn detect_timestep_shape(dims: &[i64]) -> TimestepShape {
    if dims.len() <= 1 {
        TimestepShape::Scalar1
    } else if dims.len() == 2 {
        TimestepShape::Scalar1x1
    } else if dims.len() == 4 && dims[2] == 1 && dims[3] == 1 {
        TimestepShape::Scalar1x1x1x1
    } else {
        TimestepShape::Spatial
    }
}

/// Detected ONNX RIFE model input signature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputLayout {
    /// 3+ inputs: `img0` (`[1, 3, H, W]`), `img1` (`[1, 3, H, W]`), `timestep`.
    ThreeInputs { timestep: TimestepShape },
    /// 2 inputs: concatenated `img0+img1` (`[B, 6, H, W]`) and separate `timestep`.
    TwoInputsConcat6 { timestep: TimestepShape },
    /// 1 input: concatenated channels (`[B, C, H, W]`, `C >= 7`) including timestep/grid planes.
    ConcatChannels(usize),
    /// 1 input: concatenated `img0+img1` (`[B, 6, H, W]`) with fixed `t = 0.5`.
    Concat6FixedMidpoint,
}

/// Detect which ONNX RIFE input layout a model uses from its input tensor shapes.
pub fn detect_input_layout(input_shapes: &[&[i64]]) -> InputLayout {
    if input_shapes.len() >= 3 {
        InputLayout::ThreeInputs {
            timestep: detect_timestep_shape(input_shapes[2]),
        }
    } else if input_shapes.len() == 2 {
        InputLayout::TwoInputsConcat6 {
            timestep: detect_timestep_shape(input_shapes[1]),
        }
    } else if input_shapes.len() == 1 {
        let ch = input_shapes[0]
            .get(1)
            .copied()
            .filter(|&c| c > 0)
            .map(|c| c as usize);
        match ch {
            Some(6) => InputLayout::Concat6FixedMidpoint,
            Some(c) => InputLayout::ConcatChannels(c.max(7)),
            None => InputLayout::ConcatChannels(7),
        }
    } else {
        InputLayout::ConcatChannels(7)
    }
}

/// Compute binary-search midpoint steps (`false` = left half `[lo, mid]`, `true` = right half `[mid, hi]`)
/// so a fixed `t = 0.5` model can approximate arbitrary `tau` in `(0.0, 1.0)`.
pub fn fill_midpoint_bisection_steps(tau: f32, max_depth: usize, out: &mut Vec<bool>) {
    out.clear();
    let target = tau.clamp(0.0, 1.0);
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    while out.len() < max_depth {
        let mid = 0.5 * (lo + hi);
        if (target - mid).abs() < 1e-3 {
            break;
        }
        if target < mid {
            out.push(false);
            hi = mid;
        } else {
            out.push(true);
            lo = mid;
        }
    }
}

/// Compute binary-search midpoint steps for a fixed `t = 0.5` RIFE model.
pub fn midpoint_bisection_steps(tau: f32, max_depth: usize) -> Vec<bool> {
    let mut steps = Vec::new();
    fill_midpoint_bisection_steps(tau, max_depth, &mut steps);
    steps
}

/// Two-slot padded NCHW frame cache keyed by monotonic source `frame_id` (not pointer equality).
#[derive(Debug, Default)]
pub struct NchwPairCache<T> {
    pub buf0: Vec<T>,
    pub buf1: Vec<T>,
    id0: Option<u64>,
    id1: Option<u64>,
    dims: (usize, usize),
}

impl<T> NchwPairCache<T> {
    pub fn new() -> Self {
        Self {
            buf0: Vec::new(),
            buf1: Vec::new(),
            id0: None,
            id1: None,
            dims: (0, 0),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        img0: &[u8],
        req_id0: Option<u64>,
        img1: &[u8],
        req_id1: Option<u64>,
        width: usize,
        height: usize,
        pw: usize,
        ph: usize,
        mut convert: impl FnMut(&[u8], usize, usize, usize, usize, &mut Vec<T>),
    ) {
        if self.dims != (pw, ph) {
            self.id0 = None;
            self.id1 = None;
            self.dims = (pw, ph);
        }

        let exact_hit =
            req_id0.is_some() && req_id0 == self.id0 && req_id1.is_some() && req_id1 == self.id1;
        if exact_hit {
            return;
        }

        let need_swap = (req_id0.is_some() && req_id0 == self.id1)
            || (req_id1.is_some() && req_id1 == self.id0);
        if need_swap {
            std::mem::swap(&mut self.buf0, &mut self.buf1);
            std::mem::swap(&mut self.id0, &mut self.id1);
        }

        if req_id0.is_none() || req_id0 != self.id0 {
            convert(img0, width, height, pw, ph, &mut self.buf0);
            self.id0 = req_id0;
        }
        if req_id1.is_none() || req_id1 != self.id1 {
            convert(img1, width, height, pw, ph, &mut self.buf1);
            self.id1 = req_id1;
        }
    }
}

#[cfg(feature = "native-ort")]
mod ort_backend {
    use super::*;
    use ort::{
        environment::Environment,
        ep,
        session::{builder::GraphOptimizationLevel, Session, SessionInputValue},
        value::{TensorElementType, TensorRef, ValueType},
    };

    static ORT_ENV: OnceLock<Result<Environment, String>> = OnceLock::new();

    fn prepend_dll_dir_to_path(dir: &Path) {
        let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|v| std::env::split_paths(&v).collect())
            .unwrap_or_default();
        if !paths.iter().any(|p| p == dir) {
            paths.insert(0, dir.to_path_buf());
            if let Ok(joined) = std::env::join_paths(paths) {
                unsafe {
                    std::env::set_var("PATH", joined);
                }
            }
        }
    }

    #[cfg(windows)]
    fn set_windows_dll_directory(dir: &Path) {
        use std::os::windows::ffi::OsStrExt;
        extern "system" {
            fn SetDllDirectoryW(lp_path_name: *const u16) -> i32;
        }
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = SetDllDirectoryW(wide.as_ptr());
        }
    }

    fn get_or_init_ort_env(ort_dll: &Path) -> Result<Environment, BlurError> {
        let res = ORT_ENV.get_or_init(|| {
            if let Some(parent) = ort_dll.parent() {
                prepend_dll_dir_to_path(parent);
                #[cfg(windows)]
                set_windows_dll_directory(parent);
            }
            ort::init_from(ort_dll)
                .map_err(|e| format!("failed to load ONNX Runtime {}: {e}", ort_dll.display()))?
                .with_name("x1t-blur")
                .build()
                .map_err(|e| format!("failed to initialize ONNX Runtime environment: {e}"))
        });
        res.clone().map_err(BlurError::RuntimeUnavailable)
    }

    pub struct OrtRifeInterpolator {
        session: Session,
        active_ep: String,
        input_shape_debug: String,
        ensemble: bool,
        use_f16_io: bool,
        timestep_f16: bool,
        layout: InputLayout,
        input_names: Vec<String>,
        cache_f32: NchwPairCache<f32>,
        buf_t_f32: Vec<f32>,
        buf_concat_f32: Vec<f32>,
        cache_f16: NchwPairCache<f16>,
        buf_t_f16: Vec<f16>,
        buf_concat_f16: Vec<f16>,
        cached_grid_dims: (usize, usize),
        grid_f32: Vec<f32>,
        grid_f16: Vec<f16>,
        rev_scratch: Vec<f32>,
        bisect_lo: Vec<u8>,
        bisect_hi: Vec<u8>,
        bisect_steps: Vec<bool>,
    }

    impl OrtRifeInterpolator {
        pub fn active_ep(&self) -> &str {
            &self.active_ep
        }

        pub fn input_shape_debug(&self) -> &str {
            &self.input_shape_debug
        }

        /// Run a single dummy inference so TensorRT compiles/loads its engine cache during `"init"`.
        pub fn warmup(&mut self, width: usize, height: usize) -> Result<(), BlurError> {
            let len = width
                .checked_mul(height)
                .and_then(|p| p.checked_mul(3))
                .unwrap_or(0);
            if len == 0 {
                return Ok(());
            }
            let dummy = vec![0u8; len];
            let mut out = vec![0.0_f32; len];
            self.run_once(&dummy, None, &dummy, None, width, height, 0.5, &mut out)
        }

        pub fn new(
            ort_dll: &Path,
            model_path: &Path,
            backend: &str,
            gpu_index: i32,
            fp16: bool,
            ensemble: bool,
            trt_cache_dir: Option<&Path>,
        ) -> Result<Self, BlurError> {
            let env = get_or_init_ort_env(ort_dll)?;
            let parent = ort_dll.parent().unwrap_or_else(|| Path::new("."));
            let has_trt_dll = parent.join("onnxruntime_providers_tensorrt.dll").is_file();
            let has_cuda_dll = parent.join("onnxruntime_providers_cuda.dll").is_file();
            let has_ov_dll = parent.join("onnxruntime_providers_openvino.dll").is_file();

            let dev_id = gpu_index.max(0);
            let mut ep_candidates: Vec<(&'static str, ort::ep::ExecutionProviderDispatch, bool)> =
                Vec::new();

            let make_trt = || {
                let mut trt = ep::TensorRT::default()
                    .with_device_id(dev_id)
                    .with_fp16(fp16);
                if let Some(cache) = trt_cache_dir {
                    let _ = std::fs::create_dir_all(cache);
                    let cache_str = cache.to_string_lossy().into_owned();
                    trt = trt
                        .with_engine_cache(true)
                        .with_engine_cache_path(cache_str.clone())
                        .with_timing_cache(true)
                        .with_timing_cache_path(cache_str);
                }
                trt.build().error_on_failure()
            };

            match backend.trim().to_ascii_lowercase().as_str() {
                "trt" => {
                    if has_trt_dll {
                        ep_candidates.push(("TensorRT", make_trt(), false));
                    }
                    if has_cuda_dll {
                        ep_candidates.push((
                            "CUDA",
                            ep::CUDA::default()
                                .with_device_id(dev_id)
                                .build()
                                .error_on_failure(),
                            false,
                        ));
                    }
                    ep_candidates.push((
                        "DirectML",
                        ep::DirectML::default()
                            .with_device_id(dev_id)
                            .build()
                            .error_on_failure(),
                        true,
                    ));
                }
                "cuda" => {
                    if has_cuda_dll {
                        ep_candidates.push((
                            "CUDA",
                            ep::CUDA::default()
                                .with_device_id(dev_id)
                                .build()
                                .error_on_failure(),
                            false,
                        ));
                    }
                    ep_candidates.push((
                        "DirectML",
                        ep::DirectML::default()
                            .with_device_id(dev_id)
                            .build()
                            .error_on_failure(),
                        true,
                    ));
                }
                "ov_gpu" => {
                    if has_ov_dll {
                        ep_candidates.push((
                            "OpenVINO",
                            ep::OpenVINO::default()
                                .with_device_type(format!("GPU.{dev_id}"))
                                .build()
                                .error_on_failure(),
                            false,
                        ));
                    }
                    ep_candidates.push((
                        "DirectML",
                        ep::DirectML::default()
                            .with_device_id(dev_id)
                            .build()
                            .error_on_failure(),
                        true,
                    ));
                }
                _ => {
                    ep_candidates.push((
                        "DirectML",
                        ep::DirectML::default()
                            .with_device_id(dev_id)
                            .build()
                            .error_on_failure(),
                        true,
                    ));
                }
            }

            let mut last_err = String::new();
            let mut committed: Option<(String, Session)> = None;
            for (ep_name, dispatch, is_dml) in ep_candidates {
                let mut builder = Session::builder(&env)
                    .map_err(|e| BlurError::Inference(e.to_string()))?
                    .with_optimization_level(GraphOptimizationLevel::Level3)
                    .map_err(|e| BlurError::Inference(e.to_string()))?
                    .with_intra_threads(4)
                    .map_err(|e| BlurError::Inference(e.to_string()))?
                    .with_config_entry("memory.enable_memory_arena_shrinkage", "cpu:0;gpu:0")
                    .map_err(|e| BlurError::Inference(e.to_string()))?;
                if is_dml {
                    builder = builder
                        .with_memory_pattern(false)
                        .map_err(|e| BlurError::Inference(e.to_string()))?
                        .with_parallel_execution(false)
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                }
                match builder.with_execution_providers([dispatch]) {
                    Ok(mut b) => match b.commit_from_file(model_path) {
                        Ok(sess) => {
                            eprintln!(
                                "[x1t-blur] ORT RIFE initialized with EP={ep_name} (requested={backend}, fp16={fp16}, ort={})",
                                ort_dll.display()
                            );
                            tracing::info!(
                                "ORT RIFE session initialized with EP={} (requested={}, fp16={}, ort={})",
                                ep_name,
                                backend,
                                fp16,
                                ort_dll.display()
                            );
                            committed = Some((ep_name.to_string(), sess));
                            break;
                        }
                        Err(e) => {
                            last_err = format!("{ep_name} commit failed: {e}");
                            eprintln!(
                                "[x1t-blur] ORT EP {ep_name} commit failed: {e}; trying next fallback"
                            );
                            tracing::warn!(
                                "ORT EP {ep_name} commit failed ({e}); trying next fallback"
                            );
                        }
                    },
                    Err(e) => {
                        last_err = format!("{ep_name} registration failed: {e}");
                        eprintln!(
                            "[x1t-blur] ORT EP {ep_name} registration failed: {e}; trying next fallback"
                        );
                        tracing::warn!(
                            "ORT EP {ep_name} registration failed ({e}); trying next fallback"
                        );
                    }
                }
            }

            let (active_ep, session) = match committed {
                Some(pair) => pair,
                None => {
                    tracing::warn!(
                        "All GPU EPs failed ({last_err}); falling back to CPU execution provider"
                    );
                    let sess = Session::builder(&env)
                        .map_err(|e| BlurError::Inference(e.to_string()))?
                        .with_optimization_level(GraphOptimizationLevel::Level3)
                        .map_err(|e| BlurError::Inference(e.to_string()))?
                        .commit_from_file(model_path)
                        .map_err(|e| {
                            BlurError::Inference(format!(
                                "failed to load ONNX model {} ({last_err}): {e}",
                                model_path.display()
                            ))
                        })?;
                    ("CPU".to_string(), sess)
                }
            };

            let inputs = session.inputs();
            if inputs.is_empty() {
                return Err(BlurError::Inference(
                    "ONNX RIFE model has no inputs".to_string(),
                ));
            }
            let input_names: Vec<String> = inputs.iter().map(|i| i.name().to_string()).collect();
            let input_shape_debug = inputs
                .iter()
                .map(|i| format!("{}:{:?}", i.name(), i.dtype()))
                .collect::<Vec<_>>()
                .join(", ");

            let use_f16_io = matches!(
                inputs[0].dtype(),
                ValueType::Tensor {
                    ty: TensorElementType::Float16,
                    ..
                }
            );

            let input_shapes: Vec<Vec<i64>> = inputs
                .iter()
                .map(|i| match i.dtype() {
                    ValueType::Tensor { shape, .. } => shape.iter().copied().collect(),
                    _ => Vec::new(),
                })
                .collect();
            let shape_slices: Vec<&[i64]> = input_shapes.iter().map(Vec::as_slice).collect();
            let layout = detect_input_layout(&shape_slices);

            let timestep_idx = match layout {
                InputLayout::ThreeInputs { .. } => Some(2),
                InputLayout::TwoInputsConcat6 { .. } => Some(1),
                InputLayout::ConcatChannels(_) | InputLayout::Concat6FixedMidpoint => None,
            };
            let timestep_f16 = timestep_idx
                .and_then(|idx| inputs.get(idx))
                .is_some_and(|inp| {
                    matches!(
                        inp.dtype(),
                        ValueType::Tensor {
                            ty: TensorElementType::Float16,
                            ..
                        }
                    )
                });

            Ok(Self {
                session,
                active_ep,
                input_shape_debug,
                ensemble,
                use_f16_io,
                timestep_f16,
                layout,
                input_names,
                cache_f32: NchwPairCache::new(),
                buf_t_f32: Vec::new(),
                buf_concat_f32: Vec::new(),
                cache_f16: NchwPairCache::new(),
                buf_t_f16: Vec::new(),
                buf_concat_f16: Vec::new(),
                cached_grid_dims: (0, 0),
                grid_f32: Vec::new(),
                grid_f16: Vec::new(),
                rev_scratch: Vec::new(),
                bisect_lo: Vec::new(),
                bisect_hi: Vec::new(),
                bisect_steps: Vec::new(),
            })
        }

        /// Build `vs-mlrt` `get_rife_input` 4-plane coordinate grid (`horizontal`, `vertical`, `2/(pw-1)`, `2/(ph-1)`).
        fn ensure_grid_f32(&mut self, pw: usize, ph: usize) {
            if self.cached_grid_dims == (pw, ph) && self.grid_f32.len() == 4 * pw * ph {
                return;
            }
            let plane = pw * ph;
            self.grid_f32.resize(4 * plane, 0.0);
            let inv_wm1 = if pw > 1 {
                2.0_f32 / (pw - 1) as f32
            } else {
                0.0
            };
            let inv_hm1 = if ph > 1 {
                2.0_f32 / (ph - 1) as f32
            } else {
                0.0
            };
            for y in 0..ph {
                let vy = (y as f32) * inv_hm1 - 1.0;
                let row = y * pw;
                for x in 0..pw {
                    let vx = (x as f32) * inv_wm1 - 1.0;
                    let idx = row + x;
                    self.grid_f32[idx] = vx;
                    self.grid_f32[plane + idx] = vy;
                    self.grid_f32[2 * plane + idx] = inv_wm1;
                    self.grid_f32[3 * plane + idx] = inv_hm1;
                }
            }
            self.grid_f16 = self.grid_f32.iter().map(|&v| f16::from_f32(v)).collect();
            self.cached_grid_dims = (pw, ph);
        }

        fn build_timestep_input<'a>(
            shape: TimestepShape,
            use_f16: bool,
            tau: f32,
            ph: usize,
            pw: usize,
            buf_f32: &'a mut Vec<f32>,
            buf_f16: &'a mut Vec<f16>,
        ) -> Result<SessionInputValue<'a>, BlurError> {
            let elem_count = match shape {
                TimestepShape::Scalar1
                | TimestepShape::Scalar1x1
                | TimestepShape::Scalar1x1x1x1 => 1,
                TimestepShape::Spatial => ph * pw,
            };
            if use_f16 {
                let t16 = f16::from_f32(tau);
                buf_f16.resize(elem_count, t16);
                buf_f16.fill(t16);
                let slice = buf_f16.as_slice();
                let tensor = match shape {
                    TimestepShape::Scalar1 => TensorRef::from_array_view(([1usize], slice)),
                    TimestepShape::Scalar1x1 => TensorRef::from_array_view(([1usize, 1], slice)),
                    TimestepShape::Scalar1x1x1x1 => {
                        TensorRef::from_array_view(([1usize, 1, 1, 1], slice))
                    }
                    TimestepShape::Spatial => {
                        TensorRef::from_array_view(([1usize, 1, ph, pw], slice))
                    }
                }
                .map_err(|e| BlurError::Inference(e.to_string()))?;
                Ok(tensor.into())
            } else {
                buf_f32.resize(elem_count, tau);
                buf_f32.fill(tau);
                let slice = buf_f32.as_slice();
                let tensor = match shape {
                    TimestepShape::Scalar1 => TensorRef::from_array_view(([1usize], slice)),
                    TimestepShape::Scalar1x1 => TensorRef::from_array_view(([1usize, 1], slice)),
                    TimestepShape::Scalar1x1x1x1 => {
                        TensorRef::from_array_view(([1usize, 1, 1, 1], slice))
                    }
                    TimestepShape::Spatial => {
                        TensorRef::from_array_view(([1usize, 1, ph, pw], slice))
                    }
                }
                .map_err(|e| BlurError::Inference(e.to_string()))?;
                Ok(tensor.into())
            }
        }

        #[allow(clippy::too_many_arguments)]
        fn run_once(
            &mut self,
            img0_rgb24: &[u8],
            img0_id: Option<u64>,
            img1_rgb24: &[u8],
            img1_id: Option<u64>,
            width: usize,
            height: usize,
            tau: f32,
            out_rgb_f32: &mut [f32],
        ) -> Result<(), BlurError> {
            let (pw, ph) = padded_dims(width, height, 64);
            let plane = pw * ph;

            if self.use_f16_io {
                self.cache_f16.prepare(
                    img0_rgb24,
                    img0_id,
                    img1_rgb24,
                    img1_id,
                    width,
                    height,
                    pw,
                    ph,
                    pad_rgb24_to_nchw_f16,
                );
                let t16 = f16::from_f32(tau);

                let outputs = match self.layout {
                    InputLayout::ThreeInputs { timestep } => {
                        let t0 = TensorRef::from_array_view((
                            [1usize, 3, ph, pw],
                            &*self.cache_f16.buf0,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        let t1 = TensorRef::from_array_view((
                            [1usize, 3, ph, pw],
                            &*self.cache_f16.buf1,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        let tt = Self::build_timestep_input(
                            timestep,
                            self.timestep_f16,
                            tau,
                            ph,
                            pw,
                            &mut self.buf_t_f32,
                            &mut self.buf_t_f16,
                        )?;
                        self.session
                            .run(ort::inputs![
                                self.input_names[0].as_str() => t0,
                                self.input_names[1].as_str() => t1,
                                self.input_names[2].as_str() => tt,
                            ])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                    InputLayout::TwoInputsConcat6 { timestep } => {
                        self.buf_concat_f16.resize(6 * plane, f16::ZERO);
                        self.buf_concat_f16[0..3 * plane].copy_from_slice(&self.cache_f16.buf0);
                        self.buf_concat_f16[3 * plane..6 * plane]
                            .copy_from_slice(&self.cache_f16.buf1);
                        let tin = TensorRef::from_array_view((
                            [1usize, 6, ph, pw],
                            &*self.buf_concat_f16,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        let tt = Self::build_timestep_input(
                            timestep,
                            self.timestep_f16,
                            tau,
                            ph,
                            pw,
                            &mut self.buf_t_f32,
                            &mut self.buf_t_f16,
                        )?;
                        self.session
                            .run(ort::inputs![
                                self.input_names[0].as_str() => tin,
                                self.input_names[1].as_str() => tt,
                            ])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                    InputLayout::Concat6FixedMidpoint => {
                        self.buf_concat_f16.resize(6 * plane, f16::ZERO);
                        self.buf_concat_f16[0..3 * plane].copy_from_slice(&self.cache_f16.buf0);
                        self.buf_concat_f16[3 * plane..6 * plane]
                            .copy_from_slice(&self.cache_f16.buf1);
                        let tin = TensorRef::from_array_view((
                            [1usize, 6, ph, pw],
                            &*self.buf_concat_f16,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        self.session
                            .run(ort::inputs![self.input_names[0].as_str() => tin])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                    InputLayout::ConcatChannels(ch) => {
                        if ch >= 11 {
                            self.ensure_grid_f32(pw, ph);
                        }
                        self.buf_concat_f16.resize(ch * plane, f16::ZERO);
                        self.buf_concat_f16[0..3 * plane].copy_from_slice(&self.cache_f16.buf0);
                        self.buf_concat_f16[3 * plane..6 * plane]
                            .copy_from_slice(&self.cache_f16.buf1);
                        self.buf_concat_f16[6 * plane..7 * plane].fill(t16);
                        if ch >= 11 {
                            self.buf_concat_f16[7 * plane..11 * plane]
                                .copy_from_slice(&self.grid_f16);
                        }
                        if ch > 11 {
                            self.buf_concat_f16[11 * plane..ch * plane].fill(f16::from_f32(1.0));
                        } else if ch > 7 && ch < 11 {
                            self.buf_concat_f16[7 * plane..ch * plane].fill(f16::from_f32(1.0));
                        }
                        let tin = TensorRef::from_array_view((
                            [1usize, ch, ph, pw],
                            &*self.buf_concat_f16,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        self.session
                            .run(ort::inputs![self.input_names[0].as_str() => tin])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                };

                let (_shape, slice) = outputs[0]
                    .try_extract_tensor::<f16>()
                    .map_err(|e| BlurError::Inference(e.to_string()))?;
                crop_nchw_f16_to_hwc(slice, width, height, pw, ph, out_rgb_f32);
            } else {
                self.cache_f32.prepare(
                    img0_rgb24,
                    img0_id,
                    img1_rgb24,
                    img1_id,
                    width,
                    height,
                    pw,
                    ph,
                    pad_rgb24_to_nchw_f32,
                );

                let outputs = match self.layout {
                    InputLayout::ThreeInputs { timestep } => {
                        let t0 = TensorRef::from_array_view((
                            [1usize, 3, ph, pw],
                            &*self.cache_f32.buf0,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        let t1 = TensorRef::from_array_view((
                            [1usize, 3, ph, pw],
                            &*self.cache_f32.buf1,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        let tt = Self::build_timestep_input(
                            timestep,
                            self.timestep_f16,
                            tau,
                            ph,
                            pw,
                            &mut self.buf_t_f32,
                            &mut self.buf_t_f16,
                        )?;
                        self.session
                            .run(ort::inputs![
                                self.input_names[0].as_str() => t0,
                                self.input_names[1].as_str() => t1,
                                self.input_names[2].as_str() => tt,
                            ])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                    InputLayout::TwoInputsConcat6 { timestep } => {
                        self.buf_concat_f32.resize(6 * plane, 0.0);
                        self.buf_concat_f32[0..3 * plane].copy_from_slice(&self.cache_f32.buf0);
                        self.buf_concat_f32[3 * plane..6 * plane]
                            .copy_from_slice(&self.cache_f32.buf1);
                        let tin = TensorRef::from_array_view((
                            [1usize, 6, ph, pw],
                            &*self.buf_concat_f32,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        let tt = Self::build_timestep_input(
                            timestep,
                            self.timestep_f16,
                            tau,
                            ph,
                            pw,
                            &mut self.buf_t_f32,
                            &mut self.buf_t_f16,
                        )?;
                        self.session
                            .run(ort::inputs![
                                self.input_names[0].as_str() => tin,
                                self.input_names[1].as_str() => tt,
                            ])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                    InputLayout::Concat6FixedMidpoint => {
                        self.buf_concat_f32.resize(6 * plane, 0.0);
                        self.buf_concat_f32[0..3 * plane].copy_from_slice(&self.cache_f32.buf0);
                        self.buf_concat_f32[3 * plane..6 * plane]
                            .copy_from_slice(&self.cache_f32.buf1);
                        let tin = TensorRef::from_array_view((
                            [1usize, 6, ph, pw],
                            &*self.buf_concat_f32,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        self.session
                            .run(ort::inputs![self.input_names[0].as_str() => tin])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                    InputLayout::ConcatChannels(ch) => {
                        if ch >= 11 {
                            self.ensure_grid_f32(pw, ph);
                        }
                        self.buf_concat_f32.resize(ch * plane, 0.0);
                        self.buf_concat_f32[0..3 * plane].copy_from_slice(&self.cache_f32.buf0);
                        self.buf_concat_f32[3 * plane..6 * plane]
                            .copy_from_slice(&self.cache_f32.buf1);
                        self.buf_concat_f32[6 * plane..7 * plane].fill(tau);
                        if ch >= 11 {
                            self.buf_concat_f32[7 * plane..11 * plane]
                                .copy_from_slice(&self.grid_f32);
                        }
                        if ch > 11 {
                            self.buf_concat_f32[11 * plane..ch * plane].fill(1.0);
                        } else if ch > 7 && ch < 11 {
                            self.buf_concat_f32[7 * plane..ch * plane].fill(1.0);
                        }
                        let tin = TensorRef::from_array_view((
                            [1usize, ch, ph, pw],
                            &*self.buf_concat_f32,
                        ))
                        .map_err(|e| BlurError::Inference(e.to_string()))?;
                        self.session
                            .run(ort::inputs![self.input_names[0].as_str() => tin])
                            .map_err(|e| BlurError::Inference(e.to_string()))?
                    }
                };

                let (_shape, slice) = outputs[0]
                    .try_extract_tensor::<f32>()
                    .map_err(|e| BlurError::Inference(e.to_string()))?;
                crop_nchw_f32_to_hwc(slice, width, height, pw, ph, out_rgb_f32);
            }

            Ok(())
        }

        #[allow(clippy::too_many_arguments)]
        fn interpolate_single_pass(
            &mut self,
            img0_rgb24: &[u8],
            img0_id: Option<u64>,
            img1_rgb24: &[u8],
            img1_id: Option<u64>,
            width: usize,
            height: usize,
            tau: f32,
            out_rgb_f32: &mut [f32],
        ) -> Result<(), BlurError> {
            if self.layout != InputLayout::Concat6FixedMidpoint || (tau - 0.5).abs() < 1e-3 {
                return self.run_once(
                    img0_rgb24,
                    img0_id,
                    img1_rgb24,
                    img1_id,
                    width,
                    height,
                    tau,
                    out_rgb_f32,
                );
            }

            let mut steps = std::mem::take(&mut self.bisect_steps);
            fill_midpoint_bisection_steps(tau, MAX_MIDPOINT_BISECTION_DEPTH, &mut steps);
            if steps.is_empty() {
                self.bisect_steps = steps;
                return self.run_once(
                    img0_rgb24,
                    img0_id,
                    img1_rgb24,
                    img1_id,
                    width,
                    height,
                    0.5,
                    out_rgb_f32,
                );
            }

            let len = width * height * 3;
            let mut lo = std::mem::take(&mut self.bisect_lo);
            let mut hi = std::mem::take(&mut self.bisect_hi);
            lo.resize(len, 0);
            hi.resize(len, 0);
            lo.copy_from_slice(&img0_rgb24[..len]);
            hi.copy_from_slice(&img1_rgb24[..len]);

            let res = (|| -> Result<(), BlurError> {
                let mut cur_id0 = img0_id;
                let mut cur_id1 = img1_id;
                for &go_right in &steps {
                    self.run_once(&lo, cur_id0, &hi, cur_id1, width, height, 0.5, out_rgb_f32)?;
                    if go_right {
                        f32_hwc_to_rgb24(&out_rgb_f32[..len], &mut lo[..len]);
                        cur_id0 = None;
                    } else {
                        f32_hwc_to_rgb24(&out_rgb_f32[..len], &mut hi[..len]);
                        cur_id1 = None;
                    }
                }
                self.run_once(&lo, cur_id0, &hi, cur_id1, width, height, 0.5, out_rgb_f32)
            })();

            self.bisect_lo = lo;
            self.bisect_hi = hi;
            self.bisect_steps = steps;
            res
        }

        /// Interpolate with monotonic source `frame_id` keys so NCHW padding/conversion is reused across sliding frames.
        #[allow(clippy::too_many_arguments)]
        pub fn interpolate_with_ids(
            &mut self,
            img0_rgb24: &[u8],
            img0_id: Option<u64>,
            img1_rgb24: &[u8],
            img1_id: Option<u64>,
            width: usize,
            height: usize,
            tau: f32,
            out_rgb_f32: &mut [f32],
        ) -> Result<(), BlurError> {
            self.interpolate_single_pass(
                img0_rgb24,
                img0_id,
                img1_rgb24,
                img1_id,
                width,
                height,
                tau,
                out_rgb_f32,
            )?;
            if self.ensemble {
                let len = width * height * 3;
                self.rev_scratch.resize(len, 0.0);
                let mut rev = std::mem::take(&mut self.rev_scratch);
                let res = self.interpolate_single_pass(
                    img1_rgb24,
                    img1_id,
                    img0_rgb24,
                    img0_id,
                    width,
                    height,
                    1.0 - tau,
                    &mut rev,
                );
                if res.is_ok() {
                    for (dst, &r) in out_rgb_f32.iter_mut().zip(rev.iter()) {
                        *dst = 0.5 * (*dst + r);
                    }
                }
                self.rev_scratch = rev;
                res?;
            }
            Ok(())
        }
    }

    impl FrameInterpolator for OrtRifeInterpolator {
        fn interpolate(
            &mut self,
            img0_rgb24: &[u8],
            img1_rgb24: &[u8],
            width: usize,
            height: usize,
            tau: f32,
            out_rgb_f32: &mut [f32],
        ) -> Result<(), BlurError> {
            self.interpolate_with_ids(
                img0_rgb24,
                None,
                img1_rgb24,
                None,
                width,
                height,
                tau,
                out_rgb_f32,
            )
        }
    }
}

#[cfg(feature = "native-ort")]
pub use ort_backend::OrtRifeInterpolator;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_and_crop_round_trip_preserves_unpadded_pixels() {
        let w = 70;
        let h = 45;
        let (pw, ph) = padded_dims(w, h, 64);
        assert_eq!((pw, ph), (128, 64));

        let mut src = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 3;
                src[i] = ((x * 3) % 256) as u8;
                src[i + 1] = ((y * 5) % 256) as u8;
                src[i + 2] = 170;
            }
        }

        let mut nchw = Vec::new();
        pad_rgb24_to_nchw_f32(&src, w, h, pw, ph, &mut nchw);
        let mut hwc = vec![0.0_f32; w * h * 3];
        crop_nchw_f32_to_hwc(&nchw, w, h, pw, ph, &mut hwc);

        for (s, d) in src.iter().zip(hwc.iter()) {
            let expected = f32::from(*s) / 255.0;
            assert!((expected - d).abs() < 1e-5);
        }
    }

    #[test]
    fn resolve_onnx_model_path_matches_scale_variants() {
        let dir = std::env::temp_dir().join(format!("x1t-blur-onnx-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p05 = dir.join("rife_v4.25_lite_scale05.onnx");
        let p10 = dir.join("rife_v4.25_lite_scale10.onnx");
        std::fs::write(&p05, b"stub").unwrap();
        std::fs::write(&p10, b"stub").unwrap();

        assert_eq!(
            resolve_onnx_model_path(&dir, "rife-v4.25-lite", ScaleVariant::Scale05),
            Some(p05)
        );
        assert_eq!(
            resolve_onnx_model_path(&dir, "rife-v4.25-lite", ScaleVariant::Scale10),
            Some(p10)
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_native_runtime_reuses_vs_plugins_models_and_trt() {
        let base =
            std::env::temp_dir().join(format!("x1t-blur-vsplugins-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let rt_root = base.join("runtime").join("blur");
        let vs_plugins = base.join("vs-plugins");

        std::fs::create_dir_all(rt_root.join("ort")).unwrap();
        std::fs::create_dir_all(vs_plugins.join("models").join("rife")).unwrap();
        std::fs::create_dir_all(vs_plugins.join("vsmlrt-cuda")).unwrap();

        let ort_dll = rt_root.join("ort").join(ort_dll_filename());
        std::fs::write(&ort_dll, b"dll").unwrap();
        std::fs::write(
            vs_plugins.join("vsmlrt-cuda").join("nvinfer_10.dll"),
            b"trt",
        )
        .unwrap();
        let vs_model = vs_plugins
            .join("models")
            .join("rife")
            .join("rife_v4.25_lite_ensembleFalse.onnx");
        std::fs::write(&vs_model, b"onnx").unwrap();

        let discovery =
            discover_native_runtime_with_gpu_in(&base.join("ort-gpu"), &rt_root, &vs_plugins, None);
        assert_eq!(discovery.ort_dll, Some(ort_dll));
        assert!(discovery.trt_dir.is_some());
        assert_eq!(
            discovery.discovered_models,
            vec!["rife_v4.25_lite_ensembleFalse.onnx".to_string()]
        );
        assert_eq!(
            resolve_onnx_model_path_in_dirs(
                &discovery.model_search_dirs,
                "rife-v4.25-lite",
                ScaleVariant::Scale10
            ),
            Some(vs_model)
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn detect_input_layout_handles_all_rife_signatures() {
        // Layout A: 1 input, 7 channels [1, 7, H, W] and 11 channels [1, 11, H, W]
        assert_eq!(
            detect_input_layout(&[&[1, 7, -1, -1]]),
            InputLayout::ConcatChannels(7)
        );
        assert_eq!(
            detect_input_layout(&[&[1, 11, -1, -1]]),
            InputLayout::ConcatChannels(11)
        );

        // Layout B: 2 inputs, 6-ch image + separate timestep (including RIFE v4.26 Heavy [-1, 1, 1, 1])
        assert_eq!(
            detect_input_layout(&[&[-1, 6, -1, -1], &[-1, 1, 1, 1]]),
            InputLayout::TwoInputsConcat6 {
                timestep: TimestepShape::Scalar1x1x1x1
            }
        );
        assert_eq!(
            detect_input_layout(&[&[1, 6, 1088, 1920], &[1]]),
            InputLayout::TwoInputsConcat6 {
                timestep: TimestepShape::Scalar1
            }
        );
        assert_eq!(
            detect_input_layout(&[&[1, 6, -1, -1], &[1, 1]]),
            InputLayout::TwoInputsConcat6 {
                timestep: TimestepShape::Scalar1x1
            }
        );
        assert_eq!(
            detect_input_layout(&[&[1, 6, -1, -1], &[1, 1, -1, -1]]),
            InputLayout::TwoInputsConcat6 {
                timestep: TimestepShape::Spatial
            }
        );

        // Layout C: 1 input, 6 channels [1, 6, H, W], fixed t = 0.5
        assert_eq!(
            detect_input_layout(&[&[1, 6, -1, -1]]),
            InputLayout::Concat6FixedMidpoint
        );

        // 3 inputs (including RIFE v4.25 Lite [1, 1, 1, 1])
        assert_eq!(
            detect_input_layout(&[&[1, 3, -1, -1], &[1, 3, -1, -1], &[1, 1, 1, 1]]),
            InputLayout::ThreeInputs {
                timestep: TimestepShape::Scalar1x1x1x1
            }
        );
        assert_eq!(
            detect_input_layout(&[&[1, 3, -1, -1], &[1, 3, -1, -1], &[1, 1, -1, -1]]),
            InputLayout::ThreeInputs {
                timestep: TimestepShape::Spatial
            }
        );
    }

    #[test]
    fn midpoint_bisection_steps_converges_for_standard_and_arbitrary_tau() {
        assert!(midpoint_bisection_steps(0.5, MAX_MIDPOINT_BISECTION_DEPTH).is_empty());
        assert_eq!(
            midpoint_bisection_steps(0.25, MAX_MIDPOINT_BISECTION_DEPTH),
            vec![false]
        );
        assert_eq!(
            midpoint_bisection_steps(0.75, MAX_MIDPOINT_BISECTION_DEPTH),
            vec![true]
        );
        assert_eq!(
            midpoint_bisection_steps(0.125, MAX_MIDPOINT_BISECTION_DEPTH),
            vec![false, false]
        );
        let approx_third = midpoint_bisection_steps(1.0 / 3.0, MAX_MIDPOINT_BISECTION_DEPTH);
        assert_eq!(approx_third.len(), MAX_MIDPOINT_BISECTION_DEPTH);
        assert_eq!(approx_third, vec![false, true, false, true]);
    }

    #[test]
    fn nchw_pair_cache_matches_uncached_bit_for_bit() {
        let (w, h) = (70usize, 45usize);
        let (pw, ph) = padded_dims(w, h, 64);
        let make_frame = |seed: u8| -> Vec<u8> {
            (0..(w * h * 3))
                .map(|i| seed.wrapping_add((i % 251) as u8))
                .collect()
        };
        let frames = [make_frame(11), make_frame(77), make_frame(193)];

        let mut cache = NchwPairCache::<f32>::new();
        let mut conversions = 0usize;
        let count_convert = |src: &[u8],
                             w: usize,
                             h: usize,
                             pw: usize,
                             ph: usize,
                             dst: &mut Vec<f32>,
                             counter: &mut usize| {
            *counter += 1;
            pad_rgb24_to_nchw_f32(src, w, h, pw, ph, dst);
        };

        // 1. Cold fill (0, 1) -> 2 conversions
        let mut c0 = 0usize;
        cache.prepare(
            &frames[0],
            Some(0),
            &frames[1],
            Some(1),
            w,
            h,
            pw,
            ph,
            |s, w, h, pw, ph, d| {
                count_convert(s, w, h, pw, ph, d, &mut c0);
            },
        );
        conversions += c0;
        assert_eq!(c0, 2);

        // 2. Repeated same pair (0, 1) -> 0 conversions
        let mut c1 = 0usize;
        cache.prepare(
            &frames[0],
            Some(0),
            &frames[1],
            Some(1),
            w,
            h,
            pw,
            ph,
            |s, w, h, pw, ph, d| {
                count_convert(s, w, h, pw, ph, d, &mut c1);
            },
        );
        assert_eq!(c1, 0);

        // 3. Sliding window advance (1, 2) using recycled buffer addresses -> swaps buf1->buf0, converts only frame 2
        let mut recycled = frames[0].clone();
        recycled.copy_from_slice(&frames[2]);
        let mut c2 = 0usize;
        cache.prepare(
            &frames[1],
            Some(1),
            &recycled,
            Some(2),
            w,
            h,
            pw,
            ph,
            |s, w, h, pw, ph, d| {
                count_convert(s, w, h, pw, ph, d, &mut c2);
            },
        );
        conversions += c2;
        assert_eq!(c2, 1);
        assert_eq!(conversions, 3);

        let mut ref1 = Vec::new();
        let mut ref2 = Vec::new();
        pad_rgb24_to_nchw_f32(&frames[1], w, h, pw, ph, &mut ref1);
        pad_rgb24_to_nchw_f32(&frames[2], w, h, pw, ph, &mut ref2);
        assert_eq!(cache.buf0, ref1);
        assert_eq!(cache.buf1, ref2);

        // 4. Reverse ensemble (2, 1) -> swaps without any conversion
        let mut c3 = 0usize;
        cache.prepare(
            &recycled,
            Some(2),
            &frames[1],
            Some(1),
            w,
            h,
            pw,
            ph,
            |s, w, h, pw, ph, d| {
                count_convert(s, w, h, pw, ph, d, &mut c3);
            },
        );
        assert_eq!(c3, 0);
        assert_eq!(cache.buf0, ref2);
        assert_eq!(cache.buf1, ref1);

        // 5. None IDs always invalidate even if buffer contents changed in place
        let mut c4 = 0usize;
        cache.prepare(
            &frames[0],
            None,
            &frames[1],
            None,
            w,
            h,
            pw,
            ph,
            |s, w, h, pw, ph, d| {
                count_convert(s, w, h, pw, ph, d, &mut c4);
            },
        );
        assert_eq!(c4, 2);
        let mut ref0 = Vec::new();
        pad_rgb24_to_nchw_f32(&frames[0], w, h, pw, ph, &mut ref0);
        assert_eq!(cache.buf0, ref0);
        assert_eq!(cache.buf1, ref1);
    }

    #[test]
    fn trt_cache_subdir_formats_sanitized_model_and_resolution() {
        let base = Path::new("cache_root");
        let sub = trt_cache_subdir(
            base,
            Path::new(r"C:\models\rife_v4.26_heavy_scale10.onnx"),
            1920,
            1080,
        );
        assert_eq!(sub, base.join("rife_v4_26_heavy_scale10_1920x1080"));
    }

    #[test]
    fn discover_native_runtime_prioritizes_ort_gpu_trt_cuda_over_dml() {
        let base =
            std::env::temp_dir().join(format!("x1t-blur-ortgpu-prio-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let ort_gpu = base.join("ort-gpu");
        let rt_root = base.join("runtime").join("blur");
        let vs_plugins = base.join("vs-plugins");

        std::fs::create_dir_all(&ort_gpu).unwrap();
        std::fs::create_dir_all(rt_root.join("ort")).unwrap();
        std::fs::create_dir_all(&vs_plugins).unwrap();

        let dll_name = ort_dll_filename();
        std::fs::write(rt_root.join("ort").join(dll_name), b"dml").unwrap();
        std::fs::write(ort_gpu.join(dll_name), b"gpu").unwrap();
        std::fs::write(ort_gpu.join("onnxruntime_providers_cuda.dll"), b"cu").unwrap();
        std::fs::write(ort_gpu.join("onnxruntime_providers_tensorrt.dll"), b"trt").unwrap();
        std::fs::write(ort_gpu.join("cudart64_12.dll"), b"cudart").unwrap();
        std::fs::write(ort_gpu.join("cufft64_11.dll"), b"cufft").unwrap();
        std::fs::write(ort_gpu.join("nvinfer_10.dll"), b"nvinfer").unwrap();

        let d = discover_native_runtime_with_gpu_in(&ort_gpu, &rt_root, &vs_plugins, None);
        assert_eq!(d.ort_dll, Some(ort_gpu.join(dll_name)));
        assert_eq!(d.cuda_dir, Some(ort_gpu.clone()));
        assert_eq!(d.trt_dir, Some(ort_gpu));
        assert!(d
            .available_backends
            .starts_with(&["trt".to_string(), "cuda".to_string()]));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(feature = "native-ort")]
    #[test]
    #[ignore]
    fn live_ort_gpu_loads_tensorrt_or_cuda_not_cpu() {
        use std::sync::atomic::AtomicBool;
        let rt_root = managed_blur_runtime_dir();
        let ort_gpu = managed_ort_gpu_dir();
        let manifest = crate::manifest::RuntimeManifest::default();
        let cancel = AtomicBool::new(false);
        let rt = tokio::runtime::Runtime::new().unwrap();
        let status = rt
            .block_on(crate::runtime_manager::install_gpu_runtime_pack(
                &rt_root,
                &ort_gpu,
                None,
                &manifest,
                &cancel,
                |p| eprintln!("[gpu-pack] {}: {}", p.component, p.message),
            ))
            .expect("install_gpu_runtime_pack failed");
        assert!(
            status.gpu_pack_installed,
            "gpu_pack_installed should be true"
        );

        let discovery = discover_native_runtime(None);
        let ort_dll = discovery.ort_dll.expect("ort_dll missing");
        let model_path = resolve_onnx_model_path_in_dirs(
            &discovery.model_search_dirs,
            "rife-v4.26-heavy",
            ScaleVariant::Scale10,
        )
        .expect("rife-v4.26-heavy model missing");
        let trt_cache = trt_cache_subdir(&rt_root.join("trt-test-cache"), &model_path, 1920, 1080);

        let interp = OrtRifeInterpolator::new(
            &ort_dll,
            &model_path,
            "trt",
            0,
            true,
            false,
            Some(&trt_cache),
        )
        .expect("OrtRifeInterpolator::new failed");
        let ep = interp.active_ep();
        eprintln!("[live_ort_gpu] active_ep={ep}");
        assert!(
            ep == "TensorRT" || ep == "CUDA",
            "expected TensorRT or CUDA, got {ep}"
        );
    }
}

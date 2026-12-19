use crate::settings::ScaleVariant;

/// Upstream ONNX RIFE model artifact descriptor.
/// All URLs are centralized here so mirrors (Hugging Face / Codeberg) can be swapped in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelManifestEntry {
    pub variant: &'static str,
    pub scale: ScaleVariant,
    pub filename: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Upstream ONNX Runtime shared-library archive descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrtRuntimeEntry {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    pub archive_dll_entry: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Optional GPU runtime archive component (ORT GPU + CUDA 12 / cuDNN 9 / TensorRT 10 wheels).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuPackComponent {
    pub id: &'static str,
    pub label: &'static str,
    pub filename: &'static str,
    pub marker_dll: &'static str,
    pub dll_prefixes: &'static [&'static str],
    pub url: &'static str,
    pub sha256: &'static str,
}

/// Configurable upstream runtime and model manifest consumed by `runtime_manager`.
#[derive(Debug, Clone)]
pub struct RuntimeManifest {
    pub ort_runtimes: &'static [OrtRuntimeEntry],
    pub gpu_pack_components: &'static [GpuPackComponent],
    pub models: &'static [ModelManifestEntry],
}

pub const DEFAULT_ORT_RUNTIMES: &[OrtRuntimeEntry] = &[OrtRuntimeEntry {
    id: "ort_dml",
    label: "ONNX Runtime DirectML 1.20.1 (Windows x64)",
    filename: "Microsoft.ML.OnnxRuntime.DirectML.1.20.1.nupkg",
    archive_dll_entry: "runtimes/win-x64/native/onnxruntime.dll",
    url: "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime.directml/1.20.1/microsoft.ml.onnxruntime.directml.1.20.1.nupkg",
    sha256: "6763468507b7cfc777b1334b3e174c11a540ddacb7bd4354bc2e0ec89e56eec2",
}];

pub const DEFAULT_GPU_PACK_COMPONENTS: &[GpuPackComponent] = &[
    GpuPackComponent {
        id: "onnxruntime-gpu",
        label: "ONNX Runtime GPU 1.23.0 (CUDA/TensorRT)",
        filename: "onnxruntime-win-x64-gpu-1.23.0.zip",
        marker_dll: "onnxruntime_providers_cuda.dll",
        dll_prefixes: &[
            "onnxruntime.dll",
            "onnxruntime_providers_shared.dll",
            "onnxruntime_providers_cuda.dll",
            "onnxruntime_providers_tensorrt.dll",
        ],
        url: "https://github.com/microsoft/onnxruntime/releases/download/v1.23.0/onnxruntime-win-x64-gpu-1.23.0.zip",
        sha256: "ec423825a8782c0bbd5cbfabcd984363fbb99ff084afae128719690d4db7f8d5",
    },
    GpuPackComponent {
        id: "nvidia-cuda-runtime-cu12",
        label: "NVIDIA CUDA Runtime 12.9",
        filename: "nvidia_cuda_runtime_cu12-12.9.79-py3-none-win_amd64.whl",
        marker_dll: "cudart64_12.dll",
        dll_prefixes: &["cudart64_12"],
        url: "https://files.pythonhosted.org/packages/59/df/e7c3a360be4f7b93cee39271b792669baeb3846c58a4df6dfcf187a7ffab/nvidia_cuda_runtime_cu12-12.9.79-py3-none-win_amd64.whl",
        sha256: "8e018af8fa02363876860388bd10ccb89eb9ab8fb0aa749aaf58430a9f7c4891",
    },
    GpuPackComponent {
        id: "nvidia-cublas-cu12",
        label: "NVIDIA cuBLAS 12.9",
        filename: "nvidia_cublas_cu12-12.9.2.10-py3-none-win_amd64.whl",
        marker_dll: "cublas64_12.dll",
        dll_prefixes: &["cublas64_12", "cublaslt64_12"],
        url: "https://files.pythonhosted.org/packages/20/e2/fc9a0e985249d873150276d5afb02e39a66817fedbf1a385724393e505ed/nvidia_cublas_cu12-12.9.2.10-py3-none-win_amd64.whl",
        sha256: "623f43027d40d44ceadf0043f002bd25cf353e8f13ce90b9a87057019f560661",
    },
    GpuPackComponent {
        id: "nvidia-cufft-cu12",
        label: "NVIDIA cuFFT 11.4 (CUDA 12)",
        filename: "nvidia_cufft_cu12-11.4.1.4-py3-none-win_amd64.whl",
        marker_dll: "cufft64_11.dll",
        dll_prefixes: &["cufft64_11"],
        url: "https://files.pythonhosted.org/packages/20/ee/29955203338515b940bd4f60ffdbc073428f25ef9bfbce44c9a066aedc5c/nvidia_cufft_cu12-11.4.1.4-py3-none-win_amd64.whl",
        sha256: "8e5bfaac795e93f80611f807d42844e8e27e340e0cde270dcb6c65386d795b80",
    },
    GpuPackComponent {
        id: "nvidia-cuda-nvrtc-cu12",
        label: "NVIDIA NVRTC 12.9 (CUDA 12)",
        filename: "nvidia_cuda_nvrtc_cu12-12.9.86-py3-none-win_amd64.whl",
        marker_dll: "nvrtc64_120_0.dll",
        dll_prefixes: &["nvrtc64_12", "nvrtc-builtins64_12"],
        url: "https://files.pythonhosted.org/packages/52/de/823919be3b9d0ccbf1f784035423c5f18f4267fb0123558d58b813c6ec86/nvidia_cuda_nvrtc_cu12-12.9.86-py3-none-win_amd64.whl",
        sha256: "72972ebdcf504d69462d3bcd67e7b81edd25d0fb85a2c46d3ea3517666636349",
    },
    GpuPackComponent {
        id: "nvidia-cudnn-cu12",
        label: "NVIDIA cuDNN 9",
        filename: "nvidia_cudnn_cu12-9.29.0.40-py3-none-win_amd64.whl",
        marker_dll: "cudnn64_9.dll",
        dll_prefixes: &["cudnn64_9", "cudnn_"],
        url: "https://files.pythonhosted.org/packages/3e/fe/ed733d2337cdde5af83f6520778c90d5fe6bd5e5cbca16e368e8392ae5f8/nvidia_cudnn_cu12-9.29.0.40-py3-none-win_amd64.whl",
        sha256: "69e3b98a4307d9981cdb9503e252a9c7d1d760ded838b5728db98b714ba97088",
    },
    GpuPackComponent {
        id: "tensorrt-cu12-libs",
        label: "NVIDIA TensorRT 10.16 (CUDA 12)",
        filename: "tensorrt_cu12_libs-10.16.1.11-py3-none-win_amd64.whl",
        marker_dll: "nvinfer_10.dll",
        dll_prefixes: &[
            "nvinfer_10",
            "nvinfer_plugin_10",
            "nvinfer_builder_resource",
            "nvonnxparser_10",
        ],
        url: "https://pypi.nvidia.com/tensorrt-cu12-libs/tensorrt_cu12_libs-10.16.1.11-py3-none-win_amd64.whl",
        sha256: "ed0d4536f1322aa2f76da54feb3f9bd2d14d89e4325cef02165a98f3a2c1a493",
    },
];

pub const DEFAULT_MODEL_ENTRIES: &[ModelManifestEntry] = &[
    ModelManifestEntry {
        variant: "rife-v4.25-lite",
        scale: ScaleVariant::Scale10,
        filename: "rife_v4.25_lite_scale10.onnx",
        url: "https://huggingface.co/t9749/rife-4.25-lite-onnx/resolve/main/rife_v425lite.onnx",
        sha256: "702802d0862ab78f2d72133c6bc3768e7e89b81756f7cd51d1055a2fe3d06577",
    },
    ModelManifestEntry {
        variant: "rife-v4.26-heavy",
        scale: ScaleVariant::Scale10,
        filename: "rife_v4.26_heavy_scale10.onnx",
        url: "https://huggingface.co/SOR2171/RIFE-ONNX/resolve/main/rife2_26h.onnx",
        sha256: "7f2cbbe9189f2e499046eb311c5734ff5493219387ba49f76efc4909a0a04c70",
    },
    ModelManifestEntry {
        variant: "rife-v4.9",
        scale: ScaleVariant::Scale10,
        filename: "rife_v4.9_scale10.onnx",
        url: "https://huggingface.co/yuvraj108c/rife-onnx/resolve/main/rife49_ensemble_True_scale_1_sim.onnx",
        sha256: "76e4cef9ab42fa7dd4e8f6e4aba47462051e3faa969e4bca6479784fbab0ac6f",
    },
];

impl Default for RuntimeManifest {
    fn default() -> Self {
        Self {
            ort_runtimes: DEFAULT_ORT_RUNTIMES,
            gpu_pack_components: DEFAULT_GPU_PACK_COMPONENTS,
            models: DEFAULT_MODEL_ENTRIES,
        }
    }
}

impl RuntimeManifest {
    pub fn default_ort_dml(&self) -> Option<&OrtRuntimeEntry> {
        self.ort_runtimes.iter().find(|e| e.id == "ort_dml")
    }

    pub fn find_model(&self, variant: &str, scale: ScaleVariant) -> Option<&ModelManifestEntry> {
        let norm = variant.trim().to_ascii_lowercase();
        self.models
            .iter()
            .find(|m| m.variant == norm && m.scale == scale)
            .or_else(|| self.models.iter().find(|m| m.variant == norm))
            .or_else(|| self.models.first())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_valid_sha256_hex(s: &str) -> bool {
        s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
    }

    #[test]
    fn manifest_has_no_empty_sha256_hashes() {
        let m = RuntimeManifest::default();
        assert!(!m.ort_runtimes.is_empty());
        assert!(!m.models.is_empty());
        for rt in m.ort_runtimes {
            assert!(
                is_valid_sha256_hex(rt.sha256),
                "invalid sha256 on runtime {}",
                rt.id
            );
            assert!(rt.url.starts_with("https://"));
        }
        assert!(!m.gpu_pack_components.is_empty());
        for comp in m.gpu_pack_components {
            assert!(
                is_valid_sha256_hex(comp.sha256),
                "invalid sha256 on gpu pack component {}",
                comp.id
            );
            assert!(comp.url.starts_with("https://"));
        }
        for model in m.models {
            assert!(
                is_valid_sha256_hex(model.sha256),
                "invalid sha256 on model {}",
                model.filename
            );
            assert!(model.url.starts_with("https://"));
        }
    }
}

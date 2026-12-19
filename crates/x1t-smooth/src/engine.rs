use crate::SmoothError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCapabilities {
    pub id: &'static str,
    pub active_ep: String,
    pub supports_arbitrary_timestep: bool,
    pub has_scale05_model: bool,
}

/// Pluggable frame interpolation engine abstraction (`OrtRifeEngine`, future `rife-ncnn-vulkan`, `GIMM-VFI`, `IFRNet`).
pub trait InterpolationEngine: Send {
    fn capabilities(&self) -> EngineCapabilities;

    fn interpolate_rgb24(
        &mut self,
        img0: &[u8],
        img1: &[u8],
        width: usize,
        height: usize,
        tau: f32,
        out_rgb24: &mut [u8],
    ) -> Result<(), SmoothError>;

    #[allow(clippy::too_many_arguments)]
    fn interpolate_rgb24_with_ids(
        &mut self,
        img0: &[u8],
        _img0_id: Option<u64>,
        img1: &[u8],
        _img1_id: Option<u64>,
        width: usize,
        height: usize,
        tau: f32,
        out_rgb24: &mut [u8],
    ) -> Result<(), SmoothError> {
        self.interpolate_rgb24(img0, img1, width, height, tau, out_rgb24)
    }
}

#[cfg(feature = "native-ort")]
pub struct OrtRifeEngine {
    inner: x1t_blur::rife::OrtRifeInterpolator,
    scratch_f32: Vec<f32>,
    has_scale05_model: bool,
}

#[cfg(feature = "native-ort")]
impl OrtRifeEngine {
    pub fn new(inner: x1t_blur::rife::OrtRifeInterpolator, has_scale05_model: bool) -> Self {
        Self {
            inner,
            scratch_f32: Vec::new(),
            has_scale05_model,
        }
    }

    /// Run a single dummy inference pass during `"init"` to trigger TensorRT engine compilation/load.
    pub fn warmup(&mut self, width: usize, height: usize) -> Result<(), SmoothError> {
        self.inner.warmup(width, height)?;
        Ok(())
    }

    fn prepare_scratch(
        &mut self,
        width: usize,
        height: usize,
        out_rgb24: &[u8],
    ) -> Result<usize, SmoothError> {
        let expected = width * height * 3;
        if out_rgb24.len() < expected {
            return Err(SmoothError::InvalidConfig(
                "output RGB24 buffer smaller than frame dimensions".into(),
            ));
        }
        if self.scratch_f32.len() != expected {
            self.scratch_f32.resize(expected, 0.0);
        }
        Ok(expected)
    }
}

#[cfg(feature = "native-ort")]
impl InterpolationEngine for OrtRifeEngine {
    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            id: "ort_rife",
            active_ep: self.inner.active_ep().to_string(),
            supports_arbitrary_timestep: true,
            has_scale05_model: self.has_scale05_model,
        }
    }

    fn interpolate_rgb24(
        &mut self,
        img0: &[u8],
        img1: &[u8],
        width: usize,
        height: usize,
        tau: f32,
        out_rgb24: &mut [u8],
    ) -> Result<(), SmoothError> {
        self.interpolate_rgb24_with_ids(img0, None, img1, None, width, height, tau, out_rgb24)
    }

    fn interpolate_rgb24_with_ids(
        &mut self,
        img0: &[u8],
        img0_id: Option<u64>,
        img1: &[u8],
        img1_id: Option<u64>,
        width: usize,
        height: usize,
        tau: f32,
        out_rgb24: &mut [u8],
    ) -> Result<(), SmoothError> {
        let expected = self.prepare_scratch(width, height, out_rgb24)?;
        self.inner.interpolate_with_ids(
            img0,
            img0_id,
            img1,
            img1_id,
            width,
            height,
            tau,
            &mut self.scratch_f32,
        )?;
        x1t_blur::rife::f32_hwc_to_rgb24(&self.scratch_f32, &mut out_rgb24[..expected]);
        Ok(())
    }
}

export type OutputMode = "smooth_fps" | "slow_motion";
export type GoalMode = "multiplier" | "target_fps";
export type SlowMoAudio = "mute" | "stretch";
export type OutputPreset = "mp4_h264" | "mp4_hevc" | "near_lossless" | "pro_res";

export interface QuickPickChip {
  label: string;
  multiplier: number;
  target_fps: number;
}

export interface SmoothVideoProbe {
  path: string;
  width: number;
  height: number;
  avg_fps: number;
  r_fps: number;
  source_fps: number;
  duration_s: number;
  estimated_frames: number;
  codec: string;
  pix_fmt: string | null;
  has_audio: boolean;
  audio_sample_rate: number;
  file_size_bytes: number | null;
  is_vfr: boolean;
  vfr_reason: string | null;
  smooth_max_multiplier: number;
  smooth_max_fps: number;
  slowmo_max_multiplier: number;
  recommended_smooth_max_fps: number;
  quick_picks: QuickPickChip[];
}

export interface SmoothSettings {
  output_mode: OutputMode;
  goal_mode: GoalMode;
  multiplier: number;
  target_fps: number;
  slowmo_playback_fps: number;
  slowmo_audio: SlowMoAudio;
  normalize_cfr: boolean;
  scene_detect: boolean;
  sc_threshold: number;
  flow_scale: number;
  model_variant: string;
  rife_backend: string;
  rife_gpu_index: number;
  rife_fp16: boolean;
  rife_ensemble: boolean;
  gpu_decoding: boolean;
  gpu_type: string;
  preset: OutputPreset;
  quality: number;
  encode_profile: string;
  output_dir: string;
  output_suffix: string;
}

export const DEFAULT_SMOOTH_SETTINGS: SmoothSettings = {
  output_mode: "smooth_fps",
  goal_mode: "multiplier",
  multiplier: 2.0,
  target_fps: 120.0,
  slowmo_playback_fps: 60.0,
  slowmo_audio: "mute",
  normalize_cfr: true,
  scene_detect: true,
  sc_threshold: 0.15,
  flow_scale: 1.0,
  model_variant: "rife-v4.25-lite",
  rife_backend: "auto",
  rife_gpu_index: 0,
  rife_fp16: true,
  rife_ensemble: false,
  gpu_decoding: false,
  gpu_type: "nvidia",
  preset: "mp4_h264",
  quality: 16,
  encode_profile: "quality",
  output_dir: "",
  output_suffix: "_smooth",
};

export interface SmoothProgressEvent {
  input: string;
  stage: string;
  frame: number;
  total_frames: number;
  percent: number;
  fps: number;
  message: string;
}

export interface SmoothRenderResult {
  ok: boolean;
  input: string;
  output: string | null;
  engine: string;
  active_ep: string;
  elapsed_ms: number;
  warnings: string[];
  error: string | null;
}

export interface RuntimeInstallStatus {
  ort_ready: boolean;
  models_ready: boolean;
  native_ready: boolean;
  gpu_pack_installed?: boolean;
  ort_gpu_dir?: string;
  ort_dll_path: string | null;
  runtime_dir: string;
  installed_models: string[];
  available_backends: string[];
}

export interface RuntimeInstallProgress {
  component: string;
  stage: string;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  message: string;
}

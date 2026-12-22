"use client";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Cpu,
  Download,
  FileVideo,
  FolderOpen,
  Gauge,
  Play,
  Plus,
  RefreshCw,
  SlidersHorizontal,
  Sparkles,
  Square,
  Trash2,
  Upload,
  Wind,
  X,
  XCircle,
} from "lucide-react";
import { sendToFpsPatcher, useHandoff } from "@/features/hub/handoff";
import { getTauri, invoke, listen } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

interface BlurSettings {
  engine: "auto" | "native" | "vapoursynth" | "svfi" | "ffmpeg";
  runtime_dir: string;
  svfi_dir: string;
  svfi_algo: "rife" | "DRBA" | "GmfSs";
  svfi_model: string;
  blur: boolean;
  blur_amount: number;
  blur_output_fps: number;
  blur_weighting: string;
  blur_weighting_gaussian_std_dev: number;
  blur_weighting_gaussian_mean: number;
  blur_weighting_gaussian_bound: [number, number];
  blur_gamma: number;
  interpolate: boolean;
  interpolated_fps: string;
  interpolation_method: "svp" | "rife";
  pre_interpolate: boolean;
  pre_interpolated_fps: string;
  svp_interpolation_preset: string;
  svp_interpolation_algorithm: number;
  interpolation_blocksize: number;
  interpolation_mask_area: number;
  gpu_interpolation: boolean;
  rife_gpu_index: number;
  rife_model: string;
  rife_backend: "auto" | "trt" | "ort_dml" | "ov_gpu" | "ncnn_vk";
  rife_model_variant: "rife-v4.25-lite" | "rife-v4.22-lite" | "rife-v4.15-lite" | "rife-v4.10" | "rife-v4.6";
  rife_fp16: boolean;
  rife_ensemble: boolean;
  rife_scale: number;
  rife_num_streams: number;
  scene_detect: boolean;
  sc_threshold: number;
  deduplicate: boolean;
  deduplicate_range: number;
  deduplicate_threshold: number;
  deduplicate_method: "rife" | "svp" | "old";
  timescale: boolean;
  input_timescale: number;
  output_timescale: number;
  output_timescale_audio_pitch: boolean;
  filters: boolean;
  brightness: number;
  contrast: number;
  saturation: number;
  gpu_decoding: boolean;
  gpu_type: "cpu" | "nvidia" | "amd" | "intel";
  codec: "h264" | "hevc" | "av1" | "vp9";
  encode_profile: "fast" | "balanced" | "quality";
  quality: number;
  custom_ffmpeg_filters: string;
  output_dir: string;
  output_suffix: string;
}

const DEFAULT_BLUR_SETTINGS: BlurSettings = {
  engine: "auto",
  runtime_dir: "",
  svfi_dir: "",
  svfi_algo: "rife",
  svfi_model: "official_4.26",
  blur: true,
  blur_amount: 1.0,
  blur_output_fps: 60,
  blur_weighting: "equal",
  blur_weighting_gaussian_std_dev: 2.0,
  blur_weighting_gaussian_mean: 2.0,
  blur_weighting_gaussian_bound: [0.0, 2.0],
  blur_gamma: 1.0,
  interpolate: true,
  interpolated_fps: "5x",
  interpolation_method: "svp",
  pre_interpolate: false,
  pre_interpolated_fps: "2x",
  svp_interpolation_preset: "weak",
  svp_interpolation_algorithm: 13,
  interpolation_blocksize: 8,
  interpolation_mask_area: 50,
  gpu_interpolation: true,
  rife_gpu_index: 0,
  rife_model: "",
  rife_backend: "auto",
  rife_model_variant: "rife-v4.25-lite",
  rife_fp16: true,
  rife_ensemble: false,
  rife_scale: 0.5,
  rife_num_streams: 2,
  scene_detect: true,
  sc_threshold: 0.15,
  deduplicate: false,
  deduplicate_range: 1,
  deduplicate_threshold: 0.001,
  deduplicate_method: "rife",
  timescale: false,
  input_timescale: 1.0,
  output_timescale: 1.0,
  output_timescale_audio_pitch: false,
  filters: false,
  brightness: 1.0,
  contrast: 1.0,
  saturation: 1.0,
  gpu_decoding: false,
  gpu_type: "cpu",
  codec: "h264",
  encode_profile: "balanced",
  quality: 18,
  custom_ffmpeg_filters: "",
  output_dir: "",
  output_suffix: "_x1tblur",
};

interface BlurRuntimeInfo {
  vapoursynth_available: boolean;
  vspipe_path: string | null;
  blur_script_path: string | null;
  rife_model_path: string | null;
  ffmpeg_path: string | null;
  ffprobe_path: string | null;
  active_engine: string;
  available_backends: string[];
  x1t_blur_script_path: string | null;
  trt_cache_dir: string;
  user_plugins_dir: string;
  svfi_available: boolean;
  svfi_dir: string | null;
  svfi_ols_path: string | null;
  svfi_ncnn_models_dir: string | null;
  native_available: boolean;
  native_ready: boolean;
  native_ort_path: string | null;
  native_models: string[];
}

interface BlurGpuInfo {
  index: number;
  name: string;
}

interface BlurProgressEvent {
  input: string;
  stage: string;
  frame: number;
  total_frames: number;
  percent: number;
  fps: number;
  message: string;
}

interface BlurRenderResult {
  ok: boolean;
  input: string;
  output: string | null;
  engine: string;
  elapsed_ms: number;
  error: string | null;
}

interface BlurInstallProgress {
  backend: string;
  stage: string;
  file: string;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  message: string;
}

interface BlurRuntimeProgress {
  component: string;
  stage: string;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  message: string;
}

type QueueStatus = "queued" | "rendering" | "done" | "error";

interface BlurQueueItem {
  path: string;
  status: QueueStatus;
  output?: string | null;
  error?: string | null;
  elapsedMs?: number;
  progress?: BlurProgressEvent;
}

const VIDEO_EXT = /\.(mp4|mov|m4v|mkv|webm|avi)$/i;

const WEIGHT_PRESETS = [
  "equal",
  "gaussian_sym",
  "gaussian",
  "gaussian_reverse",
  "pyramid",
  "vegas",
  "ascending",
  "descending",
  "custom",
] as const;

const SVP_PRESETS = ["weak", "film", "smooth", "animation", "default", "test"] as const;

const RIFE_BACKENDS: Array<{
  id: Exclude<BlurSettings["rife_backend"], "auto">;
  pill: string;
  label: string;
}> = [
  { id: "trt", pill: "TRT", label: "TensorRT" },
  { id: "ort_dml", pill: "DirectML", label: "DirectML" },
  { id: "ov_gpu", pill: "OpenVINO", label: "OpenVINO" },
  { id: "ncnn_vk", pill: "NCNN", label: "NCNN Vulkan" },
];

const RIFE_MODELS: BlurSettings["rife_model_variant"][] = [
  "rife-v4.25-lite",
  "rife-v4.22-lite",
  "rife-v4.15-lite",
  "rife-v4.10",
  "rife-v4.6",
];

const ENCODE_PROFILES: BlurSettings["encode_profile"][] = [
  "fast",
  "balanced",
  "quality",
];

const SVFI_MODELS_BY_ALGO: Record<BlurSettings["svfi_algo"], string[]> = {
  rife: ["official_4.26", "official_4.26_heavy", "official_4.22"],
  DRBA: ["DRBA_RIFE_v4.26", "DRBA_RIFE_v4.26_heavy"],
  GmfSs: ["GmfSs_pg_117", "GmfSs_union_v"],
};

const QUICK_PRESETS: Array<{
  id: string;
  label: string;
  descEn: string;
  descTh: string;
  patch: Partial<BlurSettings>;
}> = [
  {
    id: "smooth-60",
    label: "Smooth 60fps",
    descEn: "SVP 5x · blur 1.0 · equal",
    descTh: "SVP 5x · เบลอ 1.0 · เท่ากัน",
    patch: {
      interpolate: true,
      interpolation_method: "svp",
      interpolated_fps: "5x",
      blur: true,
      blur_output_fps: 60,
      blur_amount: 1.0,
      blur_weighting: "equal",
    },
  },
  {
    id: "rife-60",
    label: "RIFE 60fps",
    descEn: "RIFE AI 5x · gaussian sym",
    descTh: "RIFE AI 5x · เบลอโค้งสมมาตร",
    patch: {
      interpolate: true,
      interpolation_method: "rife",
      interpolated_fps: "5x",
      blur: true,
      blur_output_fps: 60,
      blur_amount: 1.0,
      blur_weighting: "gaussian_sym",
    },
  },
  {
    id: "montage-120",
    label: "Montage 120fps",
    descEn: "SVP 600fps · 120fps out",
    descTh: "SVP 600fps · ส่งออก 120fps",
    patch: {
      interpolate: true,
      interpolation_method: "svp",
      interpolated_fps: "600",
      blur: true,
      blur_output_fps: 120,
      blur_amount: 1.0,
      blur_weighting: "equal",
    },
  },
  {
    id: "subtle",
    label: "Subtle Blur",
    descEn: "SVP 4x · blur 0.5 · pyramid",
    descTh: "SVP 4x · เบลอ 0.5 · พีระมิด",
    patch: {
      interpolate: true,
      interpolation_method: "svp",
      interpolated_fps: "4x",
      blur: true,
      blur_output_fps: 60,
      blur_amount: 0.5,
      blur_weighting: "pyramid",
    },
  },
];

const COPY = {
  en: {
    title: "X1T-Blur",
    sub: "Frame interpolation and temporal motion blur pipeline powered by VapourSynth (SVP / RIFE) with FFmpeg fallback.",
    runtimeVs: "VapourSynth + RIFE/SVP",
    runtimeNative: "Native Rust GPU",
    runtimeSvfi: "SVFI Engine",
    runtimeFf: "FFmpeg Native Fallback",
    runtimeNone: "Runtime Missing",
    nativePill: "Native Rust",
    installNativeRuntime: "Install Native GPU Runtime",
    installingNativeRuntime: "Installing Native Runtime...",
    nativeInstallSub: "Downloads ONNX Runtime DirectML + RIFE v4.25-lite (~38 MB) to ~/.x1t-hub/runtime/blur without bloating the app.",
    nativeReadyMsg: "Native Rust GPU runtime is ready.",
    refresh: "Refresh",
    runtimePath: "Blur lib folder",
    autoDetected: "Auto-detected",
    pickRuntime: "Folder",
    resetRuntime: "Auto",
    presets: "Quick Presets",
    motionBlur: "Motion Blur",
    enableBlur: "Enable motion blur",
    outputFps: "Output FPS",
    blurAmount: "Blur amount",
    weighting: "Weighting curve",
    customWeights: "Custom weights",
    gamma: "Gamma",
    interpolation: "Interpolation",
    enableInterp: "Enable frame interpolation",
    method: "Method",
    targetFps: "Target FPS / Multiplier",
    rifeGpu: "RIFE GPU",
    rifeBackend: "RIFE Backend",
    rifeBackendAuto: "Auto",
    rifeModel: "RIFE Model",
    flowScale: "Flow Scale",
    scaleAuto: "Auto",
    scaleFast: "0.5x Fast",
    scaleFull: "1.0x Full",
    svfiAlgo: "SVFI Algorithm",
    svfiModel: "SVFI Model",
    rifeStreams: "Streams",
    rifeFp16: "FP16 Precision",
    rifeEnsemble: "Ensemble Mode",
    sceneDetect: "Scene Detect",
    scThreshold: "SC Threshold",
    unavailable: "Unavailable",
    svpPreset: "SVP Preset",
    blockSize: "Block size",
    maskArea: "Mask area",
    gpuInterp: "GPU interpolation",
    preInterp: "Pre-interpolate with RIFE",
    advanced: "Deduplicate, Timescale & Color",
    deduplicate: "Deduplicate frames",
    dedupMethod: "Dedup method",
    dedupRange: "Max gap",
    dedupThresh: "Threshold",
    timescale: "Timescale",
    inScale: "Input scale",
    outScale: "Output scale",
    pitch: "Adjust audio pitch",
    filters: "Color filters",
    brightness: "Brightness",
    contrast: "Contrast",
    saturation: "Saturation",
    encoding: "Encoding & Output",
    engine: "Engine",
    gpuType: "Encoder hardware",
    codec: "Codec",
    encodeProfile: "Encoder Profile",
    profileFast: "Fast",
    profileBalanced: "Balanced",
    profileQuality: "Quality",
    quality: "Quality (CRF / CQ)",
    suffix: "Output suffix",
    outFolder: "Output folder",
    sameAsSource: "Same folder as source",
    customFfmpeg: "Extra FFmpeg args",
    queue: "Render Queue",
    addVideos: "Add Videos",
    clearDone: "Clear Done",
    clearAll: "Clear All",
    render: "Render Queue",
    cancel: "Cancel",
    dropTitle: "Drop video files here or click Add Videos",
    dropSub: "Supports MP4, MOV, MKV, WEBM. Files render sequentially with live progress.",
    reveal: "Reveal",
    sendToFps: "Send to FPS",
    queued: "Queued",
    rendering: "Rendering",
    trtBuilding: "TRT Engine",
    trtBuildingMsg: "Building TensorRT Engine (First run only)...",
    done: "Done",
    error: "Failed",
    installBtn: "Install vs-mlrt",
    installTitle: "vs-mlrt GPU Backend Installer",
    installSub: "Downloads official AmusementClub/vs-mlrt runtime & RIFE models into your user plugin folder without modifying Program Files.",
    installFolder: "Target folder",
    installTrt: "TensorRT (RTX)",
    installDml: "DirectML (AMD / GTX)",
    installOv: "OpenVINO (Intel)",
    installAll: "Install All",
    installedLabel: "Installed",
    installSuccess: "Installed vs-mlrt backend successfully.",
  },
  th: {
    title: "X1T-Blur",
    sub: "แทรกเฟรมและทำโมชันเบลอความลื่นไหลด้วย VapourSynth (SVP / RIFE) พร้อมโหมดสำรอง FFmpeg",
    runtimeVs: "VapourSynth + RIFE/SVP",
    runtimeNative: "Native Rust GPU",
    runtimeSvfi: "เอนจิน SVFI",
    runtimeFf: "โหมดสำรอง FFmpeg",
    runtimeNone: "ไม่พบเอนจิน",
    nativePill: "Native Rust",
    installNativeRuntime: "ติดตั้ง Native GPU Runtime",
    installingNativeRuntime: "กำลังติดตั้ง Native Runtime...",
    nativeInstallSub: "ดาวน์โหลด ONNX Runtime DirectML + โมเดล RIFE v4.25-lite (~38 MB) ลงใน ~/.x1t-hub/runtime/blur",
    nativeReadyMsg: "Native Rust GPU Runtime พร้อมใช้งานแล้ว",
    refresh: "รีเฟรช",
    runtimePath: "โฟลเดอร์ไลบรารี Blur",
    autoDetected: "ตรวจจับอัตโนมัติ",
    pickRuntime: "เลือกโฟลเดอร์",
    resetRuntime: "อัตโนมัติ",
    presets: "พรีเซ็ตด่วน",
    motionBlur: "โมชันเบลอ",
    enableBlur: "เปิดใช้งานโมชันเบลอ",
    outputFps: "FPS ขาออก",
    blurAmount: "ความแรงเบลอ",
    weighting: "กราฟน้ำหนักเฟรม",
    customWeights: "ค่าน้ำหนักกำหนดเอง",
    gamma: "แกมมา (Gamma)",
    interpolation: "แทรกเฟรม (Interpolation)",
    enableInterp: "เปิดการแทรกเฟรม",
    method: "วิธีแทรกเฟรม",
    targetFps: "FPS เป้าหมาย / ตัวคูณ",
    rifeGpu: "การ์ดจอ RIFE",
    rifeBackend: "เอนจิน RIFE",
    rifeBackendAuto: "อัตโนมัติ",
    rifeModel: "โมเดล RIFE",
    flowScale: "สเกลประมวลผล",
    scaleAuto: "อัตโนมัติ",
    scaleFast: "0.5x เร็ว",
    scaleFull: "1.0x เต็ม",
    svfiAlgo: "อัลกอริทึม SVFI",
    svfiModel: "โมเดล SVFI",
    rifeStreams: "สตรีม",
    rifeFp16: "โหมด FP16",
    rifeEnsemble: "โหมด Ensemble",
    sceneDetect: "ตรวจจับเปลี่ยนฉาก",
    scThreshold: "เกณฑ์เปลี่ยนฉาก",
    unavailable: "ไม่พร้อมใช้งาน",
    svpPreset: "พรีเซ็ต SVP",
    blockSize: "ขนาดบล็อก",
    maskArea: "พื้นที่มาสก์",
    gpuInterp: "ใช้ GPU แทรกเฟรม",
    preInterp: "Pre-interpolate ด้วย RIFE",
    advanced: "ลบเฟรมซ้ำ, สปีด และสี",
    deduplicate: "เติมเฟรมซ้ำอัตโนมัติ",
    dedupMethod: "วิธีเติมเฟรม",
    dedupRange: "ช่วงสูงสุด",
    dedupThresh: "ค่าเกณฑ์ต่าง",
    timescale: "ปรับสปีด (Timescale)",
    inScale: "สปีดขาเข้า",
    outScale: "สปีดขาออก",
    pitch: "ปรับโทนเสียงตามสปีด",
    filters: "ปรับสีภาพ",
    brightness: "ความสว่าง",
    contrast: "คอนทราสต์",
    saturation: "ความอิ่มสี",
    encoding: "การเข้ารหัสและไฟล์ออก",
    engine: "เอนจิน",
    gpuType: "ฮาร์ดแวร์เข้ารหัส",
    codec: "โคเดก",
    encodeProfile: "โปรไฟล์เข้ารหัส",
    profileFast: "เร็ว",
    profileBalanced: "สมดุล",
    profileQuality: "คุณภาพสูง",
    quality: "คุณภาพ (CRF / CQ)",
    suffix: "คำต่อท้ายไฟล์",
    outFolder: "โฟลเดอร์ปลายทาง",
    sameAsSource: "โฟลเดอร์เดียวกับต้นฉบับ",
    customFfmpeg: "พารามิเตอร์ FFmpeg เพิ่มเติม",
    queue: "คิวเรนเดอร์",
    addVideos: "เพิ่มวิดีโอ",
    clearDone: "ล้างที่เสร็จ",
    clearAll: "ล้างทั้งหมด",
    render: "เริ่มเรนเดอร์",
    cancel: "ยกเลิก",
    dropTitle: "ลากไฟล์วิดีโอมาวางที่นี่ หรือกดปุ่มเพิ่มวิดีโอ",
    dropSub: "รองรับ MP4, MOV, MKV, WEBM เรนเดอร์ทีละไฟล์พร้อมแสดงความคืบหน้า",
    reveal: "เปิดโฟลเดอร์",
    sendToFps: "ส่งไป FPS Patcher",
    queued: "รอคิว",
    rendering: "กำลังเรนเดอร์",
    trtBuilding: "สร้าง TRT Engine",
    trtBuildingMsg: "กำลังสร้าง TensorRT Engine (เฉพาะครั้งแรก)...",
    done: "เสร็จแล้ว",
    error: "ล้มเหลว",
    installBtn: "ติดตั้ง vs-mlrt",
    installTitle: "ตัวติดตั้งเอนจิน GPU (vs-mlrt)",
    installSub: "ดาวน์โหลดปลั๊กอิน AmusementClub/vs-mlrt และโมเดล RIFE ลงโฟลเดอร์ผู้ใช้โดยไม่แก้ไฟล์ใน Program Files",
    installFolder: "โฟลเดอร์ปลายทาง",
    installTrt: "TensorRT (RTX)",
    installDml: "DirectML (AMD / GTX)",
    installOv: "OpenVINO (Intel)",
    installAll: "ติดตั้งทั้งหมด",
    installedLabel: "ติดตั้งแล้ว",
    installSuccess: "ติดตั้งเอนจิน vs-mlrt สำเร็จแล้ว",
  },
} as const;

function computePreviewWeights(settings: BlurSettings, count = 11): number[] {
  const normalize = (arr: number[]) => {
    const min = Math.min(...arr);
    const shifted = min < 0 ? arr.map((w) => w - min + 1) : arr;
    const sum = shifted.reduce((a, b) => a + b, 0) || 1;
    return shifted.map((w) => w / sum);
  };
  const scaleRange = (n: number, start: number, end: number) =>
    n <= 1 ? [start] : Array.from({ length: n }, (_, i) => start + (i * (end - start)) / (n - 1));

  const wType = settings.blur_weighting.trim();
  if (wType === "equal") return Array(count).fill(1 / count);
  if (wType === "ascending") return normalize(Array.from({ length: count }, (_, i) => i + 1));
  if (wType === "descending") return normalize(Array.from({ length: count }, (_, i) => count - i));
  if (wType === "pyramid") {
    const half = (count - 1) / 2;
    return normalize(Array.from({ length: count }, (_, i) => half - Math.abs(i - half) + 1));
  }
  if (wType === "vegas") {
    return normalize(
      count % 2 === 0 ? [1, ...Array(count - 2).fill(2), 1] : Array(count).fill(1)
    );
  }
  if (wType === "gaussian" || wType === "gaussian_reverse" || wType === "gaussian_sym") {
    const sd = Math.abs(settings.blur_weighting_gaussian_std_dev) < 1e-6 ? 1 : settings.blur_weighting_gaussian_std_dev;
    const [b0, b1] = settings.blur_weighting_gaussian_bound;
    const maxAbs = Math.max(Math.abs(b0), Math.abs(b1));
    const xs = wType === "gaussian_sym" ? scaleRange(count, -maxAbs, maxAbs) : scaleRange(count, b0, b1);
    const mean = wType === "gaussian_sym" ? 0 : settings.blur_weighting_gaussian_mean;
    const g = normalize(xs.map((x) => Math.exp(-((x - mean) ** 2) / (2 * sd * sd))));
    return wType === "gaussian_reverse" ? [...g].reverse() : g;
  }
  const nums = wType
    .split(",")
    .map((s) => Number(s.trim()))
    .filter((n) => Number.isFinite(n));
  if (nums.length > 0) {
    const idx = scaleRange(count, 0, nums.length - 0.1);
    return normalize(idx.map((v) => nums[Math.min(nums.length - 1, Math.floor(v))]));
  }
  return Array(count).fill(1 / count);
}

export function BlurTab({ lang, active }: { lang: Lang; active: boolean }) {
  const t = COPY[lang];
  const [settings, setSettings] = useState<BlurSettings>(DEFAULT_BLUR_SETTINGS);
  const [loaded, setLoaded] = useState(false);
  const [runtime, setRuntime] = useState<BlurRuntimeInfo | null>(null);
  const [gpus, setGpus] = useState<BlurGpuInfo[]>([]);
  const [queue, setQueue] = useState<BlurQueueItem[]>([]);
  const [running, setRunning] = useState(false);
  const [dragOver, setDragOver] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [openAdvanced, setOpenAdvanced] = useState(false);
  const [openEncoding, setOpenEncoding] = useState(true);
  const [installOpen, setInstallOpen] = useState(false);
  const [installingBackend, setInstallingBackend] = useState<string | null>(null);
  const [installProgress, setInstallProgress] = useState<BlurInstallProgress | null>(null);
  const [installingNativeRuntime, setInstallingNativeRuntime] = useState(false);
  const [nativeRuntimeProgress, setNativeRuntimeProgress] = useState<BlurRuntimeProgress | null>(null);

  const activeRef = useRef(active);
  activeRef.current = active;
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const saveTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);

  const isPresetWeight = WEIGHT_PRESETS.some(
    (p) => p !== "custom" && p === settings.blur_weighting
  );
  const weightSelectValue = isPresetWeight ? settings.blur_weighting : "custom";

  const refreshRuntime = useCallback(async (dirOverride?: string) => {
    try {
      const rt = await invoke<BlurRuntimeInfo>("blur_detect_runtime", {
        runtimeDir: dirOverride ?? settingsRef.current.runtime_dir,
      });
      setRuntime(rt);
      if (rt.vapoursynth_available) {
        const detectedGpus = await invoke<BlurGpuInfo[]>("blur_list_gpus", {
          runtimeDir: dirOverride ?? settingsRef.current.runtime_dir,
        }).catch(() => []);
        setGpus(detectedGpus);
      } else {
        setGpus([]);
      }
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  }, []);

  useEffect(() => {
    let alive = true;
    invoke<BlurSettings>("blur_get_settings")
      .then((s) => {
        if (!alive) return;
        const merged = { ...DEFAULT_BLUR_SETTINGS, ...s };
        setSettings(merged);
        setLoaded(true);
        void refreshRuntime(merged.runtime_dir);
      })
      .catch(() => {
        if (!alive) return;
        setLoaded(true);
        void refreshRuntime("");
      });
    return () => {
      alive = false;
    };
  }, [refreshRuntime]);

  const updateSettings = useCallback((patch: Partial<BlurSettings>) => {
    setSettings((prev) => {
      const next = { ...prev, ...patch };
      if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
      saveTimerRef.current = setTimeout(() => {
        void invoke("blur_set_settings", { settings: next }).catch(() => {});
      }, 350);
      return next;
    });
  }, []);

  const enqueuePaths = useCallback((paths: string[]) => {
    const valid = paths.filter((p) => VIDEO_EXT.test(p));
    if (valid.length === 0) return;
    setQueue((prev) => {
      const existing = new Set(prev.map((item) => item.path.toLowerCase()));
      const additions: BlurQueueItem[] = [];
      for (const p of valid) {
        if (!existing.has(p.toLowerCase())) {
          existing.add(p.toLowerCase());
          additions.push({ path: p, status: "queued" });
        }
      }
      return additions.length > 0 ? [...prev, ...additions] : prev;
    });
  }, []);

  useHandoff("blur", (payload) => {
    if (payload?.filePath) {
      enqueuePaths([payload.filePath]);
    }
  });

  useEffect(() => {
    const tauri = getTauri();
    if (!tauri) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    const handlePayload = (payload: { type: string; paths?: string[] }) => {
      if (!activeRef.current) return;
      if (payload.type === "over" || payload.type === "enter") setDragOver(true);
      else if (payload.type === "leave") setDragOver(false);
      else if (payload.type === "drop") {
        setDragOver(false);
        if (Array.isArray(payload.paths)) enqueuePaths(payload.paths);
      }
    };

    const setup = async () => {
      if (tauri.webview?.getCurrentWebview) {
        unlisten = await tauri.webview
          .getCurrentWebview()
          .onDragDropEvent((e) => handlePayload(e.payload));
      } else if (tauri.event?.listen) {
        unlisten = await tauri.event.listen("tauri://drag-drop", (e) => {
          if (activeRef.current && Array.isArray(e.payload?.paths)) enqueuePaths(e.payload.paths);
        });
      }
      if (cancelled && unlisten) unlisten();
    };
    setup().catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, [enqueuePaths]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen<BlurProgressEvent>("x1t:blur-progress", (ev) => {
      if (!ev?.input) return;
      setQueue((prev) =>
        prev.map((item) =>
          item.path.toLowerCase() === ev.input.toLowerCase()
            ? { ...item, progress: ev }
            : item
        )
      );
    })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen<BlurInstallProgress>("x1t:blur-install-progress", (ev) => {
      if (!ev) return;
      setInstallProgress(ev);
    })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    listen<BlurRuntimeProgress>("x1t:blur-runtime-progress", (ev) => {
      if (!ev) return;
      setNativeRuntimeProgress(ev);
    })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const onInstallNativeRuntime = async () => {
    if (installingNativeRuntime || installingBackend || running) return;
    setNotice(null);
    setInstallingNativeRuntime(true);
    setNativeRuntimeProgress({
      component: "native-runtime",
      stage: "fetching",
      downloaded_bytes: 0,
      total_bytes: 0,
      percent: 0,
      message: t.installingNativeRuntime,
    });
    try {
      const updated = await invoke<BlurRuntimeInfo>("blur_install_runtime", {
        runtimeDir: settingsRef.current.runtime_dir || null,
        svfiDir: settingsRef.current.svfi_dir || null,
      });
      setRuntime(updated);
      setNotice(t.nativeReadyMsg);
      void refreshRuntime(settingsRef.current.runtime_dir);
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    } finally {
      setInstallingNativeRuntime(false);
    }
  };

  const onCancelNativeRuntimeInstall = async () => {
    try {
      await invoke("blur_cancel_runtime_install");
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  };

  const onInstallBackend = async (backend: "trt" | "ort_dml" | "ov_gpu" | "all") => {
    if (installingBackend || running) return;
    setNotice(null);
    setInstallingBackend(backend);
    setInstallProgress({
      backend,
      stage: "fetching",
      file: "",
      downloaded_bytes: 0,
      total_bytes: 0,
      percent: 0,
      message: "Starting installer...",
    });
    try {
      const updated = await invoke<BlurRuntimeInfo>("blur_install_backend", {
        backend,
        runtimeDir: settingsRef.current.runtime_dir || null,
      });
      setRuntime(updated);
      setNotice(t.installSuccess);
      void refreshRuntime(settingsRef.current.runtime_dir);
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    } finally {
      setInstallingBackend(null);
    }
  };

  const onCancelInstall = async () => {
    try {
      await invoke("blur_cancel_install");
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  };

  const onPickVideos = async () => {
    try {
      const picked = await invoke<string[]>("pick_videos");
      if (Array.isArray(picked) && picked.length > 0) enqueuePaths(picked);
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  };

  const onPickOutputDir = async () => {
    try {
      const picked = await invoke<string | null>("pick_folder", {
        current: settings.output_dir || null,
      });
      if (picked) updateSettings({ output_dir: picked });
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  };

  const onPickRuntimeDir = async () => {
    try {
      const picked = await invoke<string | null>("pick_folder", {
        current: settings.runtime_dir || null,
      });
      if (picked) {
        updateSettings({ runtime_dir: picked });
        void refreshRuntime(picked);
      }
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  };

  const onRenderQueue = async () => {
    if (running) return;
    const targets = queue.filter((q) => q.status === "queued" || q.status === "error");
    if (targets.length === 0) return;

    setNotice(null);
    setRunning(true);
    if (saveTimerRef.current) clearTimeout(saveTimerRef.current);
    const snapshot = settingsRef.current;
    await invoke("blur_set_settings", { settings: snapshot }).catch(() => {});

    for (const target of targets) {
      setQueue((prev) =>
        prev.map((it) =>
          it.path === target.path
            ? { ...it, status: "rendering", error: null, progress: undefined }
            : it
        )
      );

      try {
        const res = await invoke<BlurRenderResult>("blur_render", {
          path: target.path,
          settings: snapshot,
        });
        setQueue((prev) =>
          prev.map((it) =>
            it.path === target.path
              ? {
                  ...it,
                  status: res.ok ? "done" : "error",
                  output: res.output ?? null,
                  error: res.error ?? null,
                  elapsedMs: res.elapsed_ms,
                }
              : it
          )
        );
        if (!res.ok && res.error?.includes("cancelled")) {
          break;
        }
      } catch (err) {
        const msg = typeof err === "string" ? err : String(err);
        setQueue((prev) =>
          prev.map((it) =>
            it.path === target.path ? { ...it, status: "error", error: msg } : it
          )
        );
      }
    }

    setRunning(false);
  };

  const onCancel = async () => {
    try {
      await invoke("blur_cancel");
      setNotice(lang === "th" ? "กำลังยกเลิกงานเรนเดอร์..." : "Cancelling active render...");
    } catch (err) {
      setNotice(typeof err === "string" ? err : String(err));
    }
  };

  const previewWeights = useMemo(() => computePreviewWeights(settings, 13), [settings]);
  const maxWeight = Math.max(...previewWeights, 0.001);
  const pendingCount = queue.filter((q) => q.status === "queued" || q.status === "error").length;

  const runtimeLabel =
    runtime?.active_engine === "native"
      ? t.runtimeNative
      : runtime?.active_engine === "vapoursynth"
        ? t.runtimeVs
        : runtime?.active_engine === "svfi"
          ? t.runtimeSvfi
          : runtime?.active_engine === "ffmpeg"
            ? t.runtimeFf
            : t.runtimeNone;

  const runtimeColor =
    runtime?.active_engine === "native" ||
    runtime?.active_engine === "vapoursynth" ||
    runtime?.active_engine === "svfi"
      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-400"
      : runtime?.active_engine === "ffmpeg"
        ? "border-amber-500/30 bg-amber-500/10 text-amber-300"
        : "border-red-500/30 bg-red-500/10 text-red-400";

  const availableBackends = runtime?.available_backends ?? [];
  const missingGpuBackends =
    !availableBackends.includes("trt") ||
    !availableBackends.includes("ort_dml") ||
    !availableBackends.includes("ov_gpu");

  return (
    <div className="mx-auto flex max-w-[1440px] flex-col gap-5 p-[var(--x1t-pad)]">
      <header className="flex flex-wrap items-start justify-between gap-4 border-b border-[var(--border)] pb-4">
        <div className="min-w-0">
          <div className="flex flex-wrap items-center gap-2">
            <span className="inline-flex h-8 w-8 items-center justify-center rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]">
              <Wind className="h-4 w-4" />
            </span>
            <h1 className="text-[19px] font-semibold tracking-[-0.02em] text-[var(--text)]">
              {t.title}
            </h1>
            <span
              className={`inline-flex items-center gap-1.5 rounded-full border px-2.5 py-0.5 text-[11px] font-medium ${runtimeColor}`}
            >
              <Cpu className="h-3 w-3" />
              {runtimeLabel}
            </span>
            <div className="flex flex-wrap items-center gap-1.5">
              {RIFE_BACKENDS.map((b) => {
                const isAvail = availableBackends.includes(b.id);
                return (
                  <span
                    key={b.id}
                    title={`${b.label}: ${isAvail ? "Available" : t.unavailable}`}
                    className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium transition-colors ${
                      isAvail
                        ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-400"
                        : "border-[var(--border)] bg-[var(--raised)] text-[var(--muted)] opacity-65"
                    }`}
                  >
                    <span
                      className={`h-1.5 w-1.5 rounded-full ${
                        isAvail ? "bg-emerald-400" : "bg-[var(--muted)]/50"
                      }`}
                    />
                    {b.pill}
                  </span>
                );
              })}
              {runtime && (
                <span
                  title={runtime.native_ort_path ?? t.nativeInstallSub}
                  className={`inline-flex items-center gap-1 rounded-full border px-2 py-0.5 text-[10px] font-medium transition-colors ${
                    runtime.native_ready
                      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-400"
                      : "border-[var(--border)] bg-[var(--raised)] text-[var(--muted)] opacity-75"
                  }`}
                >
                  <span
                    className={`h-1.5 w-1.5 rounded-full ${
                      runtime.native_ready ? "bg-emerald-400" : "bg-[var(--muted)]/50"
                    }`}
                  />
                  {t.nativePill}
                </span>
              )}
              {runtime?.svfi_available && (
                <span
                  title={runtime.svfi_dir ?? "SVFI"}
                  className="inline-flex items-center gap-1 rounded-full border border-cyan-500/30 bg-cyan-500/10 px-2 py-0.5 text-[10px] font-medium text-cyan-300"
                >
                  <span className="h-1.5 w-1.5 rounded-full bg-cyan-400" />
                  SVFI
                </span>
              )}
            </div>
          </div>
          <p className="mt-1.5 max-w-2xl text-xs leading-relaxed text-[var(--muted)]">{t.sub}</p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <button
            type="button"
            disabled={running}
            onClick={() => setInstallOpen((v) => !v)}
            className={`inline-flex h-9 items-center gap-1.5 rounded-[10px] border px-3 text-xs font-medium transition-colors disabled:opacity-50 ${
              installOpen || (runtime && missingGpuBackends)
                ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                : "border-[var(--border)] bg-[var(--surface)] text-[var(--text2)] hover:border-[var(--muted)] hover:text-[var(--text)]"
            }`}
          >
            <Download className="h-3.5 w-3.5" />
            <span>{t.installBtn}</span>
          </button>
          <button
            type="button"
            disabled={running}
            onClick={() => void onPickRuntimeDir()}
            title={settings.runtime_dir || runtime?.blur_script_path || t.autoDetected}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--text2)] transition-colors hover:border-[var(--muted)] hover:text-[var(--text)] disabled:opacity-50"
          >
            <FolderOpen className="h-3.5 w-3.5" />
            <span>{settings.runtime_dir ? t.runtimePath : t.pickRuntime}</span>
          </button>
          {settings.runtime_dir && (
            <button
              type="button"
              disabled={running}
              onClick={() => {
                updateSettings({ runtime_dir: "" });
                void refreshRuntime("");
              }}
              className="inline-flex h-9 items-center rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-2.5 text-xs text-[var(--muted)] hover:text-[var(--text)]"
            >
              {t.resetRuntime}
            </button>
          )}
          <button
            type="button"
            disabled={running}
            onClick={() => void refreshRuntime()}
            className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--text2)] transition-colors hover:border-[var(--muted)] hover:text-[var(--text)] disabled:opacity-50"
          >
            <RefreshCw className="h-3.5 w-3.5" />
            <span>{t.refresh}</span>
          </button>
        </div>
      </header>

      {runtime && (!runtime.native_ready || installingNativeRuntime) && (
        <section className="flex flex-wrap items-center justify-between gap-3 rounded-[14px] border border-[var(--border)] bg-[var(--surface)] px-4 py-3">
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 text-xs font-semibold text-[var(--text)]">
              <Sparkles className="h-3.5 w-3.5 text-[var(--accent-light)]" />
              <span>{t.runtimeNative}</span>
            </div>
            <p className="mt-0.5 text-[11px] text-[var(--muted)]">
              {installingNativeRuntime && nativeRuntimeProgress
                ? `${nativeRuntimeProgress.message} (${Math.round(nativeRuntimeProgress.percent)}%)`
                : t.nativeInstallSub}
            </p>
            {installingNativeRuntime && nativeRuntimeProgress && (
              <div className="mt-2 h-1.5 w-full overflow-hidden rounded-full bg-[var(--raised)]">
                <div
                  className="h-full rounded-full bg-[var(--accent)] transition-all duration-150"
                  style={{
                    width: `${Math.min(100, Math.max(4, nativeRuntimeProgress.percent || 0))}%`,
                  }}
                />
              </div>
            )}
          </div>
          {installingNativeRuntime ? (
            <button
              type="button"
              onClick={() => void onCancelNativeRuntimeInstall()}
              className="inline-flex h-8 items-center gap-1.5 rounded-[9px] border border-red-500/30 bg-red-500/10 px-3 text-xs font-medium text-red-300 transition-colors hover:bg-red-500/20"
            >
              <X className="h-3.5 w-3.5" />
              <span>{t.cancel}</span>
            </button>
          ) : (
            <button
              type="button"
              disabled={running || Boolean(installingBackend)}
              onClick={() => void onInstallNativeRuntime()}
              className="inline-flex h-8 items-center gap-1.5 rounded-[9px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 text-xs font-medium text-[var(--accent-light)] transition-colors hover:brightness-110 disabled:opacity-50"
            >
              <Download className="h-3.5 w-3.5" />
              <span>{t.installNativeRuntime}</span>
            </button>
          )}
        </section>
      )}

      {installOpen && (
        <section className="space-y-3 rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
          <div className="flex flex-wrap items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-xs font-semibold text-[var(--text)]">{t.installTitle}</div>
              <p className="mt-0.5 text-[11px] text-[var(--muted)]">{t.installSub}</p>
              {runtime?.user_plugins_dir && (
                <div className="mt-1 truncate text-[11px] text-[var(--text2)]">
                  {t.installFolder}: <span className="font-mono">{runtime.user_plugins_dir}</span>
                </div>
              )}
            </div>
            <button
              type="button"
              onClick={() => setInstallOpen(false)}
              className="text-[var(--muted)] hover:text-[var(--text)]"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="x1t-cq-4">
            {(
              [
                { id: "trt", label: t.installTrt, installed: availableBackends.includes("trt") },
                { id: "ort_dml", label: t.installDml, installed: availableBackends.includes("ort_dml") },
                { id: "ov_gpu", label: t.installOv, installed: availableBackends.includes("ov_gpu") },
                {
                  id: "all",
                  label: t.installAll,
                  installed:
                    availableBackends.includes("trt") &&
                    availableBackends.includes("ort_dml") &&
                    availableBackends.includes("ov_gpu"),
                },
              ] as const
            ).map((btn) => (
              <button
                key={btn.id}
                type="button"
                disabled={Boolean(installingBackend) || running}
                onClick={() => void onInstallBackend(btn.id)}
                className={`flex h-9 items-center justify-between gap-2 rounded-[10px] border px-3 text-xs font-medium transition-colors disabled:opacity-50 ${
                  btn.id === "all"
                    ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)] hover:brightness-110"
                    : "border-[var(--border)] bg-[var(--raised)] text-[var(--text)] hover:border-[var(--muted)]"
                }`}
              >
                <span className="truncate">{btn.label}</span>
                {btn.installed ? (
                  <span className="inline-flex shrink-0 items-center gap-1 text-[10px] text-emerald-400">
                    <CheckCircle2 className="h-3 w-3" />
                    {t.installedLabel}
                  </span>
                ) : (
                  <Download className="h-3.5 w-3.5 shrink-0 opacity-75" />
                )}
              </button>
            ))}
          </div>

          {installingBackend && installProgress && (
            <div className="space-y-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <span className="font-medium text-[var(--text)]">{installProgress.message}</span>
                <div className="flex items-center gap-2">
                  <span className="tabular-nums text-[var(--muted)]">
                    {installProgress.total_bytes > 0
                      ? `${(installProgress.downloaded_bytes / (1024 * 1024)).toFixed(1)} / ${(installProgress.total_bytes / (1024 * 1024)).toFixed(1)} MB (${installProgress.percent.toFixed(0)}%)`
                      : installProgress.stage}
                  </span>
                  <button
                    type="button"
                    onClick={() => void onCancelInstall()}
                    className="inline-flex h-6 items-center gap-1 rounded-[6px] bg-red-500/85 px-2 text-[11px] font-medium text-white hover:bg-red-500"
                  >
                    <Square className="h-2.5 w-2.5 fill-current" />
                    {t.cancel}
                  </button>
                </div>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface)]">
                <div
                  className={`h-full rounded-full bg-[var(--accent)] transition-[width] duration-200 ${
                    installProgress.stage === "extracting" || installProgress.stage === "fetching"
                      ? "animate-pulse"
                      : ""
                  }`}
                  style={{
                    width: `${
                      installProgress.total_bytes > 0
                        ? Math.max(4, installProgress.percent)
                        : 25
                    }%`,
                  }}
                />
              </div>
            </div>
          )}
        </section>
      )}

      {notice && (
        <div className="flex items-center justify-between gap-3 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-4 py-2.5 text-xs text-[var(--text)]">
          <span>{notice}</span>
          <button
            type="button"
            onClick={() => setNotice(null)}
            className="text-[var(--muted)] hover:text-[var(--text)]"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {!loaded ? (
        <div className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-8 text-center text-xs text-[var(--muted)]">
          Loading settings…
        </div>
      ) : (
        <div className="x1t-cq-blur-grid">
          {/* Left Settings Rail */}
          <aside className="min-w-0 space-y-4">
            {/* Quick Presets */}
            <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="mb-2.5 flex items-center gap-1.5 text-xs font-semibold text-[var(--text2)]">
                <Sparkles className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                <span>{t.presets}</span>
              </div>
              <div className="grid grid-cols-2 gap-2">
                {QUICK_PRESETS.map((p) => {
                  const isActive =
                    settings.interpolation_method === p.patch.interpolation_method &&
                    settings.interpolated_fps === p.patch.interpolated_fps &&
                    settings.blur_output_fps === p.patch.blur_output_fps &&
                    Math.abs(settings.blur_amount - (p.patch.blur_amount ?? 1)) < 0.01 &&
                    settings.blur_weighting === p.patch.blur_weighting;
                  return (
                    <button
                      key={p.id}
                      type="button"
                      disabled={running}
                      onClick={() => updateSettings(p.patch)}
                      className={`rounded-[10px] border p-2.5 text-left transition-colors ${
                        isActive
                          ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--text)]"
                          : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--muted)]"
                      }`}
                    >
                      <div className="text-xs font-semibold">{p.label}</div>
                      <div className="mt-0.5 text-[0.6875rem] text-[var(--muted)]">
                        {lang === "th" ? p.descTh : p.descEn}
                      </div>
                    </button>
                  );
                })}
              </div>
            </section>

            {/* Motion Blur */}
            <section className="space-y-3 rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-[var(--text2)]">{t.motionBlur}</span>
                <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={settings.blur}
                    disabled={running}
                    onChange={(e) => updateSettings({ blur: e.target.checked })}
                    className="accent-[var(--accent)]"
                  />
                  <span>{t.enableBlur}</span>
                </label>
              </div>

              <div className="grid grid-cols-3 gap-2">
                {[60, 120].map((fpsVal) => (
                  <button
                    key={fpsVal}
                    type="button"
                    disabled={running || !settings.blur}
                    onClick={() => updateSettings({ blur_output_fps: fpsVal })}
                    className={`h-9 rounded-[10px] border text-xs font-semibold tabular-nums transition-colors ${
                      settings.blur_output_fps === fpsVal
                        ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                        : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--muted)]"
                    }`}
                  >
                    {fpsVal} FPS
                  </button>
                ))}
                <input
                  type="number"
                  min={1}
                  max={480}
                  aria-label={t.outputFps}
                  value={settings.blur_output_fps}
                  disabled={running || !settings.blur}
                  onChange={(e) =>
                    updateSettings({
                      blur_output_fps: Math.max(1, Number(e.target.value) || 60),
                    })
                  }
                  className="h-9 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                />
              </div>

              <div>
                <div className="mb-1 flex items-center justify-between text-xs">
                  <span className="text-[var(--muted)]">{t.blurAmount}</span>
                  <span className="font-semibold tabular-nums text-[var(--text)]">
                    {settings.blur_amount.toFixed(2)}
                  </span>
                </div>
                <input
                  type="range"
                  min={0}
                  max={2}
                  step={0.05}
                  disabled={running || !settings.blur}
                  value={settings.blur_amount}
                  onChange={(e) =>
                    updateSettings({ blur_amount: Number(e.target.value) })
                  }
                  className="w-full accent-[var(--accent)]"
                />
              </div>

              <div>
                <div className="mb-1.5 flex items-center justify-between text-xs">
                  <span className="text-[var(--muted)]">{t.weighting}</span>
                </div>
                <select
                  value={weightSelectValue}
                  disabled={running || !settings.blur}
                  onChange={(e) => {
                    const val = e.target.value;
                    updateSettings({
                      blur_weighting: val === "custom" ? "1, 2, 3, 2, 1" : val,
                    });
                  }}
                  className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text)]"
                >
                  {WEIGHT_PRESETS.map((w) => (
                    <option key={w} value={w}>
                      {w}
                    </option>
                  ))}
                </select>

                {/* Inline SVG weighting curve preview */}
                <div className="mt-2 rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-2">
                  <svg
                    viewBox="0 0 130 34"
                    className="h-8 w-full"
                    aria-label="Weighting curve preview"
                  >
                    {previewWeights.map((w, idx) => {
                      const barH = Math.max(3, (w / maxWeight) * 28);
                      return (
                        <rect
                          key={idx}
                          x={idx * 10 + 1}
                          y={32 - barH}
                          width={7}
                          height={barH}
                          rx={1.5}
                          fill="var(--accent-light)"
                          opacity={0.45 + 0.55 * (w / maxWeight)}
                        />
                      );
                    })}
                  </svg>
                </div>
              </div>

              {weightSelectValue === "custom" && (
                <div>
                  <label className="mb-1 block text-xs text-[var(--muted)]">
                    {t.customWeights}
                  </label>
                  <input
                    type="text"
                    value={settings.blur_weighting}
                    disabled={running || !settings.blur}
                    onChange={(e) => updateSettings({ blur_weighting: e.target.value })}
                    placeholder="1, 2, 3, 2, 1"
                    className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text)]"
                  />
                </div>
              )}

              {(weightSelectValue === "gaussian" ||
                weightSelectValue === "gaussian_reverse" ||
                weightSelectValue === "gaussian_sym") && (
                <div className="grid grid-cols-2 gap-2 pt-1">
                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">Std Dev</label>
                    <input
                      type="number"
                      step={0.1}
                      value={settings.blur_weighting_gaussian_std_dev}
                      disabled={running || !settings.blur}
                      onChange={(e) =>
                        updateSettings({
                          blur_weighting_gaussian_std_dev: Number(e.target.value) || 1,
                        })
                      }
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                    />
                  </div>
                  {weightSelectValue !== "gaussian_sym" && (
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">Mean</label>
                      <input
                        type="number"
                        step={0.1}
                        value={settings.blur_weighting_gaussian_mean}
                        disabled={running || !settings.blur}
                        onChange={(e) =>
                          updateSettings({
                            blur_weighting_gaussian_mean: Number(e.target.value) || 0,
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                      />
                    </div>
                  )}
                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">Bound Min</label>
                    <input
                      type="number"
                      step={0.1}
                      value={settings.blur_weighting_gaussian_bound[0]}
                      disabled={running || !settings.blur}
                      onChange={(e) =>
                        updateSettings({
                          blur_weighting_gaussian_bound: [
                            Number(e.target.value) || 0,
                            settings.blur_weighting_gaussian_bound[1],
                          ],
                        })
                      }
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                    />
                  </div>
                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">Bound Max</label>
                    <input
                      type="number"
                      step={0.1}
                      value={settings.blur_weighting_gaussian_bound[1]}
                      disabled={running || !settings.blur}
                      onChange={(e) =>
                        updateSettings({
                          blur_weighting_gaussian_bound: [
                            settings.blur_weighting_gaussian_bound[0],
                            Number(e.target.value) || 2,
                          ],
                        })
                      }
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                    />
                  </div>
                </div>
              )}

              <div>
                <div className="mb-1 flex items-center justify-between text-xs">
                  <span className="text-[var(--muted)]">{t.gamma}</span>
                  <span className="font-semibold tabular-nums text-[var(--text)]">
                    {settings.blur_gamma.toFixed(2)}
                  </span>
                </div>
                <input
                  type="range"
                  min={1}
                  max={2.2}
                  step={0.05}
                  disabled={running || !settings.blur}
                  value={settings.blur_gamma}
                  onChange={(e) =>
                    updateSettings({ blur_gamma: Number(e.target.value) })
                  }
                  className="w-full accent-[var(--accent)]"
                />
              </div>
            </section>

            {/* Interpolation */}
            <section className="space-y-3 rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-[var(--text2)]">
                  {t.interpolation}
                </span>
                <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-[var(--text2)]">
                  <input
                    type="checkbox"
                    checked={settings.interpolate}
                    disabled={running}
                    onChange={(e) => updateSettings({ interpolate: e.target.checked })}
                    className="accent-[var(--accent)]"
                  />
                  <span>{t.enableInterp}</span>
                </label>
              </div>

              <div className="grid grid-cols-2 gap-2">
                {(["svp", "rife"] as const).map((m) => (
                  <button
                    key={m}
                    type="button"
                    disabled={running || !settings.interpolate}
                    onClick={() => updateSettings({ interpolation_method: m })}
                    className={`h-9 rounded-[10px] border text-xs font-semibold uppercase transition-colors ${
                      settings.interpolation_method === m
                        ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                        : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--muted)]"
                    }`}
                  >
                    {m}
                  </button>
                ))}
              </div>

              <div>
                <label className="mb-1.5 block text-xs text-[var(--muted)]">{t.targetFps}</label>
                <div className="grid grid-cols-5 gap-1.5">
                  {["5x", "10x", "600", "1200"].map((val) => (
                    <button
                      key={val}
                      type="button"
                      disabled={running || !settings.interpolate}
                      onClick={() => updateSettings({ interpolated_fps: val })}
                      className={`h-8 rounded-[8px] border text-xs font-medium tabular-nums transition-colors ${
                        settings.interpolated_fps === val
                          ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                          : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)]"
                      }`}
                    >
                      {val}
                    </button>
                  ))}
                  <input
                    type="text"
                    value={settings.interpolated_fps}
                    disabled={running || !settings.interpolate}
                    onChange={(e) => updateSettings({ interpolated_fps: e.target.value })}
                    className="h-8 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                  />
                </div>
              </div>

              {settings.interpolation_method === "rife" ? (
                <div>
                  <label className="mb-1 block text-xs text-[var(--muted)]">{t.rifeGpu}</label>
                  <select
                    value={settings.rife_gpu_index}
                    disabled={running || !settings.interpolate}
                    onChange={(e) =>
                      updateSettings({ rife_gpu_index: Number(e.target.value) || 0 })
                    }
                    className="h-9 w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 text-xs text-[var(--text)]"
                  >
                    {gpus.length > 0 ? (
                      gpus.map((g) => (
                        <option key={g.index} value={g.index}>
                          [{g.index}] {g.name}
                        </option>
                      ))
                    ) : (
                      <option value={0}>GPU 0 (Default)</option>
                    )}
                  </select>
                </div>
              ) : (
                <>
                  <div className="grid grid-cols-3 gap-2">
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.svpPreset}
                      </label>
                      <select
                        value={settings.svp_interpolation_preset}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({ svp_interpolation_preset: e.target.value })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        {SVP_PRESETS.map((p) => (
                          <option key={p} value={p}>
                            {p}
                          </option>
                        ))}
                      </select>
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.blockSize}
                      </label>
                      <select
                        value={settings.interpolation_blocksize}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({
                            interpolation_blocksize: Number(e.target.value) || 8,
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                      >
                        {[4, 8, 16, 32].map((b) => (
                          <option key={b} value={b}>
                            {b}
                          </option>
                        ))}
                      </select>
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.maskArea}
                      </label>
                      <input
                        type="number"
                        min={0}
                        max={500}
                        value={settings.interpolation_mask_area}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({
                            interpolation_mask_area: Number(e.target.value) || 0,
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                      />
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5 text-xs text-[var(--text2)]">
                    <label className="inline-flex cursor-pointer items-center gap-2">
                      <input
                        type="checkbox"
                        checked={settings.gpu_interpolation}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({ gpu_interpolation: e.target.checked })
                        }
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.gpuInterp}</span>
                    </label>

                    <label className="inline-flex cursor-pointer items-center gap-2">
                      <input
                        type="checkbox"
                        checked={settings.pre_interpolate}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({ pre_interpolate: e.target.checked })
                        }
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.preInterp}</span>
                    </label>
                  </div>

                  {settings.pre_interpolate && (
                    <div className="grid grid-cols-2 gap-2">
                      <input
                        type="text"
                        value={settings.pre_interpolated_fps}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({ pre_interpolated_fps: e.target.value })
                        }
                        placeholder="2x"
                        className="h-8 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                      />
                      <select
                        value={settings.rife_gpu_index}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({ rife_gpu_index: Number(e.target.value) || 0 })
                        }
                        className="h-8 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        {gpus.length > 0 ? (
                          gpus.map((g) => (
                            <option key={g.index} value={g.index}>
                              [{g.index}] {g.name}
                            </option>
                          ))
                        ) : (
                          <option value={0}>GPU 0</option>
                        )}
                      </select>
                    </div>
                  )}
                </>
              )}

              {(settings.interpolation_method === "rife" || settings.pre_interpolate) && (
                <div className="space-y-2.5 border-t border-[var(--border)] pt-3">
                  <div className="grid grid-cols-2 gap-2">
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.rifeBackend}
                      </label>
                      <select
                        value={settings.rife_backend}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({
                            rife_backend: e.target.value as BlurSettings["rife_backend"],
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        <option value="auto">{t.rifeBackendAuto}</option>
                        {RIFE_BACKENDS.map((b) => {
                          const disabledOpt =
                            runtime !== null && !availableBackends.includes(b.id);
                          return (
                            <option key={b.id} value={b.id} disabled={disabledOpt}>
                              {b.label}
                              {disabledOpt ? ` (${t.unavailable})` : ""}
                            </option>
                          );
                        })}
                      </select>
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.rifeModel}
                      </label>
                      <select
                        value={settings.rife_model_variant}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({
                            rife_model_variant: e.target
                              .value as BlurSettings["rife_model_variant"],
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        {RIFE_MODELS.map((m) => (
                          <option key={m} value={m}>
                            {m}
                          </option>
                        ))}
                      </select>
                    </div>
                  </div>

                  <div className="grid grid-cols-[1fr_88px] gap-2">
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.flowScale}
                      </label>
                      <div className="grid grid-cols-3 gap-1.5">
                        {(
                          [
                            { val: 0.0, label: t.scaleAuto },
                            { val: 0.5, label: t.scaleFast },
                            { val: 1.0, label: t.scaleFull },
                          ] as const
                        ).map((opt) => {
                          const isSelected = Math.abs(settings.rife_scale - opt.val) < 0.01;
                          return (
                            <button
                              key={opt.val}
                              type="button"
                              disabled={running || !settings.interpolate}
                              onClick={() => updateSettings({ rife_scale: opt.val })}
                              className={`h-8 rounded-[8px] border text-xs font-medium tabular-nums transition-colors ${
                                isSelected
                                  ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                                  : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--muted)]"
                              }`}
                            >
                              {opt.label}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.rifeStreams}
                      </label>
                      <select
                        value={settings.rife_num_streams}
                        disabled={running || !settings.interpolate}
                        onChange={(e) =>
                          updateSettings({
                            rife_num_streams: Number(e.target.value) || 2,
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                      >
                        {[1, 2, 3, 4].map((s) => (
                          <option key={s} value={s}>
                            {s}
                          </option>
                        ))}
                      </select>
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-x-4 gap-y-2 pt-0.5 text-xs text-[var(--text2)]">
                    <label className="inline-flex cursor-pointer items-center gap-1.5">
                      <input
                        type="checkbox"
                        checked={settings.rife_fp16}
                        disabled={running || !settings.interpolate}
                        onChange={(e) => updateSettings({ rife_fp16: e.target.checked })}
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.rifeFp16}</span>
                    </label>

                    <label className="inline-flex cursor-pointer items-center gap-1.5">
                      <input
                        type="checkbox"
                        checked={settings.rife_ensemble}
                        disabled={running || !settings.interpolate}
                        onChange={(e) => updateSettings({ rife_ensemble: e.target.checked })}
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.rifeEnsemble}</span>
                    </label>

                    <label className="inline-flex cursor-pointer items-center gap-1.5">
                      <input
                        type="checkbox"
                        checked={settings.scene_detect}
                        disabled={running || !settings.interpolate}
                        onChange={(e) => updateSettings({ scene_detect: e.target.checked })}
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.sceneDetect}</span>
                    </label>
                  </div>

                  {settings.scene_detect && (
                    <div className="flex items-center justify-between gap-2">
                      <label className="text-[11px] text-[var(--muted)]">{t.scThreshold}</label>
                      <input
                        type="number"
                        min={0.05}
                        max={0.5}
                        step={0.01}
                        value={settings.sc_threshold}
                        disabled={running || !settings.interpolate}
                        onChange={(e) => {
                          const v = parseFloat(e.target.value);
                          if (Number.isFinite(v)) updateSettings({ sc_threshold: v });
                        }}
                        onBlur={() =>
                          updateSettings({
                            sc_threshold: Number(
                              Math.min(0.5, Math.max(0.05, settings.sc_threshold || 0.15)).toFixed(2)
                            ),
                          })
                        }
                        className="h-8 w-24 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                      />
                    </div>
                  )}
                </div>
              )}

              {settings.engine === "svfi" && (
                <div className="grid grid-cols-2 gap-2 border-t border-[var(--border)] pt-3">
                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">
                      {t.svfiAlgo}
                    </label>
                    <select
                      value={settings.svfi_algo}
                      disabled={running || !settings.interpolate}
                      onChange={(e) => {
                        const algo = e.target.value as BlurSettings["svfi_algo"];
                        const models = SVFI_MODELS_BY_ALGO[algo] ?? [];
                        updateSettings({
                          svfi_algo: algo,
                          svfi_model: models.includes(settings.svfi_model)
                            ? settings.svfi_model
                            : (models[0] ?? "official_4.26"),
                        });
                      }}
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                    >
                      <option value="rife">rife</option>
                      <option value="DRBA">DRBA</option>
                      <option value="GmfSs">GmfSs</option>
                    </select>
                  </div>
                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">
                      {t.svfiModel}
                    </label>
                    <select
                      value={settings.svfi_model}
                      disabled={running || !settings.interpolate}
                      onChange={(e) => updateSettings({ svfi_model: e.target.value })}
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                    >
                      {(SVFI_MODELS_BY_ALGO[settings.svfi_algo] ?? SVFI_MODELS_BY_ALGO.rife).map(
                        (m) => (
                          <option key={m} value={m}>
                            {m}
                          </option>
                        )
                      )}
                    </select>
                  </div>
                </div>
              )}
            </section>

            {/* Advanced (Deduplicate, Timescale & Color) */}
            <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
              <button
                type="button"
                aria-expanded={openAdvanced}
                onClick={() => setOpenAdvanced((v) => !v)}
                className="flex w-full items-center justify-between px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
              >
                <span className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text2)]">
                  <SlidersHorizontal className="h-3.5 w-3.5 text-[var(--accent-light)]" />
                  <span>{t.advanced}</span>
                </span>
                {openAdvanced ? (
                  <ChevronUp className="h-3.5 w-3.5 text-[var(--muted)]" />
                ) : (
                  <ChevronDown className="h-3.5 w-3.5 text-[var(--muted)]" />
                )}
              </button>

              {openAdvanced && (
                <div className="space-y-4 border-t border-[var(--border)] p-4">
                  {/* Deduplicate */}
                  <div className="space-y-2">
                    <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-[var(--text)]">
                      <input
                        type="checkbox"
                        checked={settings.deduplicate}
                        disabled={running}
                        onChange={(e) => updateSettings({ deduplicate: e.target.checked })}
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.deduplicate}</span>
                    </label>
                    {settings.deduplicate && (
                      <div className="grid grid-cols-3 gap-2">
                        <div>
                          <label className="mb-1 block text-[11px] text-[var(--muted)]">
                            {t.dedupMethod}
                          </label>
                          <select
                            value={settings.deduplicate_method}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({
                                deduplicate_method: e.target.value as "rife" | "svp" | "old",
                              })
                            }
                            className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                          >
                            <option value="rife">rife</option>
                            <option value="svp">svp</option>
                            <option value="old">old</option>
                          </select>
                        </div>
                        <div>
                          <label className="mb-1 block text-[11px] text-[var(--muted)]">
                            {t.dedupRange}
                          </label>
                          <input
                            type="number"
                            value={settings.deduplicate_range}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({
                                deduplicate_range: Number(e.target.value) ?? 1,
                              })
                            }
                            className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                          />
                        </div>
                        <div>
                          <label className="mb-1 block text-[11px] text-[var(--muted)]">
                            {t.dedupThresh}
                          </label>
                          <input
                            type="number"
                            step={0.0005}
                            value={settings.deduplicate_threshold}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({
                                deduplicate_threshold: Number(e.target.value) || 0.001,
                              })
                            }
                            className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                          />
                        </div>
                      </div>
                    )}
                  </div>

                  {/* Timescale */}
                  <div className="space-y-2 border-t border-[var(--border)] pt-3">
                    <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-[var(--text)]">
                      <input
                        type="checkbox"
                        checked={settings.timescale}
                        disabled={running}
                        onChange={(e) => updateSettings({ timescale: e.target.checked })}
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.timescale}</span>
                    </label>
                    {settings.timescale && (
                      <div className="space-y-2">
                        <div className="grid grid-cols-2 gap-2">
                          <div>
                            <label className="mb-1 block text-[11px] text-[var(--muted)]">
                              {t.inScale}
                            </label>
                            <input
                              type="number"
                              step={0.1}
                              min={0.1}
                              value={settings.input_timescale}
                              disabled={running}
                              onChange={(e) =>
                                updateSettings({
                                  input_timescale: Number(e.target.value) || 1,
                                })
                              }
                              className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                            />
                          </div>
                          <div>
                            <label className="mb-1 block text-[11px] text-[var(--muted)]">
                              {t.outScale}
                            </label>
                            <input
                              type="number"
                              step={0.1}
                              min={0.1}
                              value={settings.output_timescale}
                              disabled={running}
                              onChange={(e) =>
                                updateSettings({
                                  output_timescale: Number(e.target.value) || 1,
                                })
                              }
                              className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                            />
                          </div>
                        </div>
                        <label className="inline-flex cursor-pointer items-center gap-2 text-xs text-[var(--text2)]">
                          <input
                            type="checkbox"
                            checked={settings.output_timescale_audio_pitch}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({
                                output_timescale_audio_pitch: e.target.checked,
                              })
                            }
                            className="accent-[var(--accent)]"
                          />
                          <span>{t.pitch}</span>
                        </label>
                      </div>
                    )}
                  </div>

                  {/* Color filters */}
                  <div className="space-y-2 border-t border-[var(--border)] pt-3">
                    <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-[var(--text)]">
                      <input
                        type="checkbox"
                        checked={settings.filters}
                        disabled={running}
                        onChange={(e) => updateSettings({ filters: e.target.checked })}
                        className="accent-[var(--accent)]"
                      />
                      <span>{t.filters}</span>
                    </label>
                    {settings.filters && (
                      <div className="grid grid-cols-3 gap-2">
                        <div>
                          <label className="mb-1 block text-[11px] text-[var(--muted)]">
                            {t.brightness}
                          </label>
                          <input
                            type="number"
                            step={0.05}
                            value={settings.brightness}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({ brightness: Number(e.target.value) || 1 })
                            }
                            className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                          />
                        </div>
                        <div>
                          <label className="mb-1 block text-[11px] text-[var(--muted)]">
                            {t.contrast}
                          </label>
                          <input
                            type="number"
                            step={0.05}
                            value={settings.contrast}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({ contrast: Number(e.target.value) || 1 })
                            }
                            className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                          />
                        </div>
                        <div>
                          <label className="mb-1 block text-[11px] text-[var(--muted)]">
                            {t.saturation}
                          </label>
                          <input
                            type="number"
                            step={0.05}
                            value={settings.saturation}
                            disabled={running}
                            onChange={(e) =>
                              updateSettings({ saturation: Number(e.target.value) || 1 })
                            }
                            className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs tabular-nums text-[var(--text)]"
                          />
                        </div>
                      </div>
                    )}
                  </div>
                </div>
              )}
            </section>

            {/* Encoding & Output */}
            <section className="overflow-hidden rounded-[14px] border border-[var(--border)] bg-[var(--surface)]">
              <button
                type="button"
                aria-expanded={openEncoding}
                onClick={() => setOpenEncoding((v) => !v)}
                className="flex w-full items-center justify-between px-4 py-3 text-left transition-colors hover:bg-[var(--raised)]/50"
              >
                <span className="text-xs font-semibold text-[var(--text2)]">{t.encoding}</span>
                {openEncoding ? (
                  <ChevronUp className="h-3.5 w-3.5 text-[var(--muted)]" />
                ) : (
                  <ChevronDown className="h-3.5 w-3.5 text-[var(--muted)]" />
                )}
              </button>

              {openEncoding && (
                <div className="space-y-3 border-t border-[var(--border)] p-4">
                  <div className="grid grid-cols-3 gap-2">
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.engine}
                      </label>
                      <select
                        value={settings.engine}
                        disabled={running}
                        onChange={(e) =>
                          updateSettings({
                            engine: e.target.value as BlurSettings["engine"],
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        <option value="auto">auto</option>
                        <option value="native" disabled={runtime !== null && !runtime.native_ready}>
                          native{runtime !== null && !runtime.native_ready ? ` (${t.unavailable})` : ""}
                        </option>
                        <option value="vapoursynth">vapoursynth</option>
                        <option value="svfi" disabled={runtime !== null && !runtime.svfi_available}>
                          svfi{runtime !== null && !runtime.svfi_available ? ` (${t.unavailable})` : ""}
                        </option>
                        <option value="ffmpeg">ffmpeg</option>
                      </select>
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.gpuType}
                      </label>
                      <select
                        value={settings.gpu_type}
                        disabled={running}
                        onChange={(e) =>
                          updateSettings({
                            gpu_type: e.target.value as BlurSettings["gpu_type"],
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        <option value="cpu">CPU</option>
                        <option value="nvidia">NVIDIA</option>
                        <option value="amd">AMD</option>
                        <option value="intel">Intel QSV</option>
                      </select>
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.codec}
                      </label>
                      <select
                        value={settings.codec}
                        disabled={running}
                        onChange={(e) =>
                          updateSettings({
                            codec: e.target.value as BlurSettings["codec"],
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--text)]"
                      >
                        <option value="h264">H.264</option>
                        <option value="hevc">HEVC</option>
                        <option value="av1">AV1</option>
                        <option value="vp9">VP9</option>
                      </select>
                    </div>
                  </div>

                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">
                      {t.encodeProfile}
                    </label>
                    <div className="grid grid-cols-3 gap-1.5">
                      {ENCODE_PROFILES.map((prof) => {
                        const label =
                          prof === "fast"
                            ? t.profileFast
                            : prof === "balanced"
                              ? t.profileBalanced
                              : t.profileQuality;
                        return (
                          <button
                            key={prof}
                            type="button"
                            disabled={running}
                            onClick={() => updateSettings({ encode_profile: prof })}
                            className={`h-8 rounded-[8px] border text-xs font-medium transition-colors ${
                              settings.encode_profile === prof
                                ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)]"
                                : "border-[var(--border)] bg-[var(--raised)] text-[var(--text2)] hover:border-[var(--muted)]"
                            }`}
                          >
                            {label}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  <div className="grid grid-cols-2 gap-2">
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.quality}
                      </label>
                      <input
                        type="number"
                        min={1}
                        max={51}
                        value={settings.quality}
                        disabled={running}
                        onChange={(e) =>
                          updateSettings({
                            quality: Math.min(51, Math.max(1, Number(e.target.value) || 18)),
                          })
                        }
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs tabular-nums text-[var(--text)]"
                      />
                    </div>
                    <div>
                      <label className="mb-1 block text-[11px] text-[var(--muted)]">
                        {t.suffix}
                      </label>
                      <input
                        type="text"
                        value={settings.output_suffix}
                        disabled={running}
                        onChange={(e) => updateSettings({ output_suffix: e.target.value })}
                        placeholder="_x1tblur"
                        className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text)]"
                      />
                    </div>
                  </div>

                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">
                      {t.outFolder}
                    </label>
                    <div className="flex gap-2">
                      <input
                        type="text"
                        readOnly
                        value={settings.output_dir || t.sameAsSource}
                        className="h-8 min-w-0 flex-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)]"
                      />
                      <button
                        type="button"
                        disabled={running}
                        onClick={() => void onPickOutputDir()}
                        className="h-8 shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] hover:text-[var(--text)]"
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                      </button>
                      {settings.output_dir && (
                        <button
                          type="button"
                          disabled={running}
                          onClick={() => updateSettings({ output_dir: "" })}
                          className="h-8 shrink-0 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2 text-xs text-[var(--muted)] hover:text-[var(--text)]"
                        >
                          <X className="h-3.5 w-3.5" />
                        </button>
                      )}
                    </div>
                  </div>

                  <div>
                    <label className="mb-1 block text-[11px] text-[var(--muted)]">
                      {t.customFfmpeg}
                    </label>
                    <input
                      type="text"
                      value={settings.custom_ffmpeg_filters}
                      disabled={running}
                      onChange={(e) =>
                        updateSettings({ custom_ffmpeg_filters: e.target.value })
                      }
                      placeholder="-b:v 20M"
                      className="h-8 w-full rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text)]"
                    />
                  </div>
                </div>
              )}
            </section>
          </aside>

          {/* Right Queue & Drop Workspace */}
          <section className="flex min-w-0 flex-col gap-4">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2">
                <h2 className="text-sm font-semibold text-[var(--text)]">{t.queue}</h2>
                <span className="rounded-full border border-[var(--border)] bg-[var(--surface)] px-2 py-0.5 text-[11px] tabular-nums text-[var(--muted)]">
                  {queue.length}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  disabled={running}
                  onClick={() => void onPickVideos()}
                  className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--text2)] transition-colors hover:border-[var(--muted)] hover:text-[var(--text)] disabled:opacity-50"
                >
                  <Plus className="h-3.5 w-3.5" />
                  <span>{t.addVideos}</span>
                </button>
                {queue.some((q) => q.status === "done") && (
                  <button
                    type="button"
                    disabled={running}
                    onClick={() =>
                      setQueue((prev) => prev.filter((q) => q.status !== "done"))
                    }
                    className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--muted)] hover:text-[var(--text)] disabled:opacity-50"
                  >
                    <span>{t.clearDone}</span>
                  </button>
                )}
                {queue.length > 0 && (
                  <button
                    type="button"
                    disabled={running}
                    onClick={() => setQueue([])}
                    className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--border)] bg-[var(--surface)] px-3 text-xs font-medium text-[var(--muted)] hover:text-[var(--danger)] disabled:opacity-50"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                    <span>{t.clearAll}</span>
                  </button>
                )}
                {running ? (
                  <button
                    type="button"
                    onClick={() => void onCancel()}
                    className="inline-flex h-9 items-center gap-1.5 rounded-[10px] bg-red-500/90 px-4 text-xs font-semibold text-white transition-colors hover:bg-red-500"
                  >
                    <Square className="h-3.5 w-3.5 fill-current" />
                    <span>{t.cancel}</span>
                  </button>
                ) : (
                  <button
                    type="button"
                    disabled={pendingCount === 0 || runtime?.active_engine === "unavailable"}
                    onClick={() => void onRenderQueue()}
                    className="prism-btn-primary x1t-cta x1t-press inline-flex h-9 items-center gap-1.5 rounded-[10px] bg-[var(--accent)] px-4 text-xs font-semibold text-white transition-[background-color,transform] duration-150 ease-[var(--ease-out)] hover:bg-[var(--accent-hover)] disabled:opacity-45"
                  >
                    <Play className="h-3.5 w-3.5 fill-current" />
                    <span>
                      {t.render} {pendingCount > 0 ? `(${pendingCount})` : ""}
                    </span>
                  </button>
                )}
              </div>
            </div>

            {queue.length === 0 ? (
              <button
                type="button"
                onClick={() => void onPickVideos()}
                className={`flex min-h-[300px] flex-col items-center justify-center gap-3 rounded-[14px] border-2 border-dashed p-8 text-center transition-colors ${
                  dragOver
                    ? "border-[var(--accent)] bg-[var(--accent-dim)]"
                    : "border-[var(--border)] bg-[var(--surface)]/70 hover:border-[var(--muted)]"
                }`}
              >
                <span className="inline-flex h-12 w-12 items-center justify-center rounded-[12px] border border-[var(--border)] bg-[var(--raised)] text-[var(--accent-light)]">
                  <Upload className="h-5 w-5" />
                </span>
                <div>
                  <div className="text-sm font-semibold text-[var(--text)]">{t.dropTitle}</div>
                  <div className="mt-1 text-xs text-[var(--muted)]">{t.dropSub}</div>
                </div>
              </button>
            ) : (
              <div
                className={`space-y-2.5 rounded-[14px] border p-3 transition-colors ${
                  dragOver
                    ? "border-[var(--accent)] bg-[var(--accent-dim)]"
                    : "border-[var(--border)] bg-[var(--surface)]/60"
                }`}
              >
                {queue.map((item) => {
                  const name = item.path.split(/[/\\]/).pop() || item.path;
                  const outName = item.output?.split(/[/\\]/).pop() || item.output;
                  const pct = item.progress?.percent ?? 0;
                  const isTrtBuild =
                    item.status === "rendering" && item.progress?.stage === "trt-build";
                  return (
                    <div
                      key={item.path}
                      className="rounded-[12px] border border-[var(--border)] bg-[var(--surface)] p-3.5"
                    >
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-2.5">
                          <FileVideo className="h-4 w-4 shrink-0 text-[var(--accent-light)]" />
                          <div className="min-w-0">
                            <div className="truncate text-xs font-semibold text-[var(--text)]">
                              {name}
                            </div>
                            <div className="truncate text-[11px] text-[var(--muted)]">
                              {item.path}
                            </div>
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-2">
                          {item.status === "queued" && (
                            <span className="rounded-full border border-[var(--border)] bg-[var(--raised)] px-2.5 py-0.5 text-[11px] text-[var(--muted)]">
                              {t.queued}
                            </span>
                          )}
                          {item.status === "rendering" &&
                            (isTrtBuild ? (
                              <span className="inline-flex items-center gap-1.5 rounded-full border border-amber-500/30 bg-amber-500/10 px-2.5 py-0.5 text-[11px] font-medium text-amber-300">
                                <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-amber-400" />
                                {t.trtBuilding}
                              </span>
                            ) : (
                              <span className="inline-flex items-center gap-1.5 rounded-full border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 py-0.5 text-[11px] font-medium tabular-nums text-[var(--accent-light)]">
                                {t.rendering} {pct > 0 ? `${pct.toFixed(0)}%` : ""}
                              </span>
                            ))}
                          {item.status === "done" && (
                            <span className="inline-flex items-center gap-1 rounded-full border border-emerald-500/30 bg-emerald-500/10 px-2.5 py-0.5 text-[11px] font-medium text-emerald-400">
                              <CheckCircle2 className="h-3 w-3" />
                              {t.done}
                              {item.elapsedMs
                                ? ` · ${(item.elapsedMs / 1000).toFixed(1)}s`
                                : ""}
                            </span>
                          )}
                          {item.status === "error" && (
                            <span className="inline-flex items-center gap-1 rounded-full border border-red-500/30 bg-red-500/10 px-2.5 py-0.5 text-[11px] font-medium text-red-400">
                              <XCircle className="h-3 w-3" />
                              {t.error}
                            </span>
                          )}

                          {item.status === "done" && item.output && (
                            <>
                              <button
                                type="button"
                                onClick={() =>
                                  void invoke("reveal_file", { path: item.output })
                                }
                                className="inline-flex h-7 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-[11px] font-medium text-[var(--text2)] hover:text-[var(--text)]"
                              >
                                <FolderOpen className="h-3 w-3" />
                                <span>{t.reveal}</span>
                              </button>
                              <button
                                type="button"
                                onClick={() =>
                                  sendToFpsPatcher({
                                    filePath: item.output!,
                                    source: "blur",
                                  })
                                }
                                className="inline-flex h-7 items-center gap-1 rounded-[8px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-2.5 text-[11px] font-medium text-[var(--accent-light)] hover:brightness-110"
                              >
                                <Gauge className="h-3 w-3" />
                                <span>{t.sendToFps}</span>
                              </button>
                            </>
                          )}

                          {item.status !== "rendering" && (
                            <button
                              type="button"
                              aria-label="Remove item"
                              onClick={() =>
                                setQueue((prev) =>
                                  prev.filter((q) => q.path !== item.path)
                                )
                              }
                              className="inline-flex h-7 w-7 items-center justify-center rounded-[8px] text-[var(--muted)] hover:bg-[var(--raised)] hover:text-[var(--danger)]"
                            >
                              <X className="h-3.5 w-3.5" />
                            </button>
                          )}
                        </div>
                      </div>

                      {item.status === "rendering" &&
                        (isTrtBuild ? (
                          <div className="mt-2.5 space-y-1">
                            <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--raised)]">
                              <div className="h-full w-full animate-pulse rounded-full bg-amber-400/80" />
                            </div>
                            <div className="flex items-center justify-between text-[11px] text-amber-300/90">
                              <span>{item.progress?.message || t.trtBuildingMsg}</span>
                            </div>
                          </div>
                        ) : (
                          <div className="mt-2.5 space-y-1">
                            <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--raised)]">
                              <div
                                className="h-full rounded-full bg-[var(--accent)] transition-[width] duration-200"
                                style={{
                                  width: `${
                                    pct > 0 ? Math.max(4, pct) : 12
                                  }%`,
                                }}
                              />
                            </div>
                            {item.progress && (
                              <div className="flex items-center justify-between text-[11px] tabular-nums text-[var(--muted)]">
                                <span>
                                  {item.progress.stage} · Frame {item.progress.frame}
                                  {item.progress.total_frames > 0
                                    ? ` / ${item.progress.total_frames}`
                                    : ""}
                                </span>
                                <span>
                                  {item.progress.fps > 0
                                    ? `${item.progress.fps.toFixed(1)} fps`
                                    : ""}
                                </span>
                              </div>
                            )}
                          </div>
                        ))}

                      {item.status === "done" && outName && (
                        <div className="mt-2 truncate text-[11px] text-emerald-400/90">
                          → {item.output}
                        </div>
                      )}

                      {item.status === "error" && item.error && (
                        <div className="mt-2 flex items-start gap-1.5 rounded-[8px] border border-red-500/20 bg-red-500/5 p-2 text-[11px] text-red-300">
                          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                          <pre className="whitespace-pre-wrap break-all font-sans">
                            {item.error}
                          </pre>
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </div>
      )}
    </div>
  );
}

import { invoke } from "@/lib/tauri";

export type GpuVendor = "NVIDIA" | "AMD" | "Intel" | "Other";

export interface GpuAdapterInfo {
  name: string;
  vendor: GpuVendor;
  vram_total_mb: number | null;
  vram_free_mb: number | null;
  driver_version: string | null;
}

export interface FfmpegEncoderCaps {
  h264_nvenc: boolean;
  hevc_nvenc: boolean;
  av1_nvenc: boolean;
  h264_qsv: boolean;
  hevc_qsv: boolean;
  h264_amf: boolean;
  hevc_amf: boolean;
  libx264: boolean;
  libx265: boolean;
  libsvtav1: boolean;
  libaom_av1: boolean;
  libwebp: boolean;
  libwebp_anim: boolean;
}

export interface FfmpegFilterCaps {
  libplacebo: boolean;
  zscale: boolean;
  tonemap: boolean;
  palettegen: boolean;
  paletteuse: boolean;
}

export interface FfmpegMuxerCaps {
  avif: boolean;
  webp: boolean;
  gif: boolean;
}

export interface FfmpegCapabilities {
  available: boolean;
  version: string | null;
  encoders: FfmpegEncoderCaps;
  filters: FfmpegFilterCaps;
  muxers: FfmpegMuxerCaps;
}

export interface HardwareProfile {
  os_version: string;
  cpu_model: string;
  logical_cores: number;
  total_ram_mb: number;
  gpus: GpuAdapterInfo[];
  ffmpeg: FfmpegCapabilities;
  gifski_path: string | null;
}

export interface ClipFixSettings {
  customGifskiPath: string | null;
}

export interface VideoColorInfo {
  width: number;
  height: number;
  pixFmt: string | null;
  colorSpace: string | null;
  colorPrimaries: string | null;
  colorTransfer: string | null;
  fps: number;
  durationS: number;
  hasAudio: boolean;
  isHdr: boolean;
  hdrLabel: string | null;
}

export type HdrMode = "auto" | "forcePq" | "forceHlg" | "off";
export type ToneMapAlgo = "bt2446a" | "spline" | "reinhard" | "mobius";
export type VerticalMode = "splitFacecam" | "fullscreenCrop" | "blurredFill";
export type VerticalResolution = "r1080x1920" | "r720x1280";
export type VideoEncoderChoice = "auto" | "nvenc" | "qsv" | "amf" | "libx264";
export type LoopFormat = "gifPalette" | "gifski" | "webp" | "avif";

export interface NormalizedRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export interface HdrToSdrRequest {
  inputPath: string;
  outputPath: string | null;
  hdrMode: HdrMode;
  tonemapAlgo: ToneMapAlgo;
  preferCpuFallback: boolean;
  encoder: VideoEncoderChoice;
}

export interface VerticalLayoutRequest {
  inputPath: string;
  outputPath: string | null;
  mode: VerticalMode;
  resolution: VerticalResolution;
  topRatio: number;
  dividerPx: number;
  dividerColor: string;
  facecamRect: NormalizedRect;
  gameplayRect: NormalizedRect;
  encoder: VideoEncoderChoice;
  applyHdrToSdr: boolean;
  hdrMode: HdrMode;
  tonemapAlgo: ToneMapAlgo;
  preferCpuFallback: boolean;
}

export interface LoopExportRequest {
  inputPath: string;
  outputPath: string | null;
  format: LoopFormat;
  startSec: number | null;
  endSec: number | null;
  fps: number;
  maxWidth: number | null;
  squareSize: number | null;
  quality: number;
  loopCount: number;
  applyHdrToSdr: boolean;
  hdrMode: HdrMode;
  tonemapAlgo: ToneMapAlgo;
  preferCpuFallback: boolean;
  copyToClipboard: boolean;
}

export interface ClipFixMediaProbe {
  info: VideoColorInfo;
  previewDataUrl: string;
  timestampSec: number;
}

export interface HdrPreviewPair {
  beforeDataUrl: string;
  afterDataUrl: string;
  timestampSec: number;
  usedFilter: string;
  fallbackWarning: string | null;
}

export interface SafeZoneDef {
  id: string;
  label: string;
  top: number;
  bottom: number;
  left: number;
  right: number;
  actionRail: { x: number; y: number; w: number; h: number } | null;
}

export function getHardwareDiagnostics(): Promise<HardwareProfile> {
  return invoke<HardwareProfile>("get_hardware_diagnostics");
}

export function refreshHardwareDiagnostics(): Promise<HardwareProfile> {
  return invoke<HardwareProfile>("refresh_hardware_diagnostics");
}

export function getDiagnosticsMarkdown(forceRefresh = false): Promise<string> {
  return invoke<string>("get_diagnostics_markdown", { forceRefresh });
}

export function getClipFixSettings(): Promise<ClipFixSettings> {
  return invoke<ClipFixSettings>("get_clip_fix_settings");
}

export function setClipFixSettings(settings: ClipFixSettings): Promise<ClipFixSettings> {
  return invoke<ClipFixSettings>("set_clip_fix_settings", { settings });
}

export function pickGifskiBinary(): Promise<string | null> {
  return invoke<string | null>("pick_gifski_binary");
}

export function probeClipFixMedia(
  path: string,
  timestampSec: number | null = null
): Promise<ClipFixMediaProbe> {
  return invoke<ClipFixMediaProbe>("probe_clip_fix_media", {
    req: { path, timestampSec },
  });
}

export function generateHdrPreviewPair(req: {
  path: string;
  timestampSec: number;
  hdrMode: HdrMode;
  tonemapAlgo: ToneMapAlgo;
  preferCpuFallback: boolean;
}): Promise<HdrPreviewPair> {
  return invoke<HdrPreviewPair>("generate_hdr_preview_pair", { req });
}

export function generateLayoutPreviewFrame(
  path: string,
  timestampSec: number
): Promise<string> {
  return invoke<string>("generate_layout_preview_frame", {
    req: { path, timestampSec },
  });
}

export function enqueueHdrToSdr(req: HdrToSdrRequest): Promise<{ id: string }> {
  return invoke<{ id: string }>("enqueue_hdr_to_sdr", { req });
}

export function enqueueVerticalLayout(req: VerticalLayoutRequest): Promise<{ id: string }> {
  return invoke<{ id: string }>("enqueue_vertical_layout", { req });
}

export function enqueueLoopExport(req: LoopExportRequest): Promise<{ id: string }> {
  return invoke<{ id: string }>("enqueue_loop_export", { req });
}

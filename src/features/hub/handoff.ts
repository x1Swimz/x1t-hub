"use client";

import { useEffect, useRef } from "react";

export type HandoffTarget =
  | "downloader"
  | "checker"
  | "fps"
  | "overlay"
  | "blur"
  | "smooth"
  | "compress"
  | "clipfix"
  | "tools"
  | "activity";

export interface FpsHandoffPayload {
  filePath: string;
  source?: "downloader" | "quick-patch" | "blur" | "smooth";
  suggestedProfile?: string;
  autoQueue?: boolean;
}

export interface BlurHandoffPayload {
  filePath: string;
  source?: "downloader" | "fps" | "smooth";
}

export interface SmoothHandoffPayload {
  filePath: string;
  source?: "downloader" | "fps" | "blur";
}

export interface CompressHandoffPayload {
  filePath: string;
}

export interface ClipFixHandoffPayload {
  filePath?: string;
  tab?: "hdr" | "layout" | "loop";
}

export interface ToolsHandoffPayload {
  tab?: "loudness" | "trim" | "reframe" | "subtitle" | "chain";
}

export interface ActivityHandoffPayload {
  focusJobId?: string;
}

export interface DownloaderHandoffPayload {
  url: string;
  mediaType?: "video" | "audio";
  source?: "checker";
  title?: string;
}

export interface CheckerHandoffPayload {
  url: string;
  source?: "downloader" | "fps";
}

export interface OverlayHandoffPayload {
  action?: "start" | "stop" | "configure";
}

export interface HandoffPayloadMap {
  downloader: DownloaderHandoffPayload;
  checker: CheckerHandoffPayload;
  fps: FpsHandoffPayload;
  overlay: OverlayHandoffPayload;
  blur: BlurHandoffPayload;
  smooth: SmoothHandoffPayload;
  compress: CompressHandoffPayload;
  clipfix: ClipFixHandoffPayload;
  tools: ToolsHandoffPayload;
  activity: ActivityHandoffPayload;
}

export interface HandoffEnvelope<T extends HandoffTarget = HandoffTarget> {
  id: number;
  target: T;
  payload: HandoffPayloadMap[T];
  switchTab: boolean;
  timestamp: number;
}

export interface EmitHandoffOptions {
  switchTab?: boolean;
}

const MAX_PENDING_PER_TARGET = 20;

let nextEnvelopeId = 1;

const pendingQueues: { [K in HandoffTarget]: Array<HandoffEnvelope<K>> } = {
  downloader: [],
  checker: [],
  fps: [],
  overlay: [],
  blur: [],
  smooth: [],
  compress: [],
  clipfix: [],
  tools: [],
  activity: [],
};

const targetListeners: {
  [K in HandoffTarget]: Set<(envelope: HandoffEnvelope<K>) => void>;
} = {
  downloader: new Set(),
  checker: new Set(),
  fps: new Set(),
  overlay: new Set(),
  blur: new Set(),
  smooth: new Set(),
  compress: new Set(),
  clipfix: new Set(),
  tools: new Set(),
  activity: new Set(),
};

const navigationListeners = new Set<(target: HandoffTarget) => void>();

export function emitHandoff<T extends HandoffTarget>(
  target: T,
  payload: HandoffPayloadMap[T],
  options?: EmitHandoffOptions
): HandoffEnvelope<T> {
  const envelope: HandoffEnvelope<T> = {
    id: nextEnvelopeId++,
    target,
    payload,
    switchTab: options?.switchTab ?? true,
    timestamp: Date.now(),
  };

  if (envelope.switchTab) {
    navigationListeners.forEach((listener) => listener(target));
  }

  const listeners = targetListeners[target];
  if (listeners.size > 0) {
    listeners.forEach((listener) => listener(envelope));
  } else {
    const queue = pendingQueues[target];
    queue.push(envelope);
    if (queue.length > MAX_PENDING_PER_TARGET) {
      queue.splice(0, queue.length - MAX_PENDING_PER_TARGET);
    }
  }

  return envelope;
}

export function subscribeHandoff<T extends HandoffTarget>(
  target: T,
  listener: (envelope: HandoffEnvelope<T>) => void
): () => void {
  const listeners = targetListeners[target];
  listeners.add(listener);

  const queue = pendingQueues[target];
  if (queue.length > 0) {
    const pending = queue.splice(0, queue.length);
    for (const envelope of pending) {
      listener(envelope);
    }
  }

  return () => {
    listeners.delete(listener);
  };
}

export function subscribeHandoffNavigation(
  listener: (target: HandoffTarget) => void
): () => void {
  navigationListeners.add(listener);
  return () => {
    navigationListeners.delete(listener);
  };
}

export function sendToFpsPatcher(
  payload: FpsHandoffPayload,
  options?: EmitHandoffOptions
): HandoffEnvelope<"fps"> {
  return emitHandoff("fps", payload, options);
}

export function sendToBlur(
  payload: BlurHandoffPayload,
  options?: EmitHandoffOptions
): HandoffEnvelope<"blur"> {
  return emitHandoff("blur", payload, options);
}

export function sendToSmooth(
  payload: SmoothHandoffPayload,
  options?: EmitHandoffOptions
): HandoffEnvelope<"smooth"> {
  return emitHandoff("smooth", payload, options);
}

export function queueInDownloader(
  payload: DownloaderHandoffPayload,
  options?: EmitHandoffOptions
): HandoffEnvelope<"downloader"> {
  return emitHandoff("downloader", payload, options);
}

export function useHandoff<T extends HandoffTarget>(
  target: T,
  handler: (payload: HandoffPayloadMap[T], envelope: HandoffEnvelope<T>) => void
): void {
  const handlerRef = useRef(handler);
  handlerRef.current = handler;

  useEffect(() => {
    return subscribeHandoff(target, (envelope) => {
      handlerRef.current(envelope.payload, envelope);
    });
  }, [target]);
}

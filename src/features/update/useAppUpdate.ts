"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke, listen } from "@/lib/tauri";

export interface AppUpdate {
  available: boolean;
  can_install: boolean;
  current_version: string;
  latest_version: string;
  release_notes: string;
  published_at: string;
  fallback_url: string;
  message: string | null;
}

export interface UpdateProgress {
  stage: "downloading" | "installing";
  downloaded: number;
  total: number | null;
}

const CHECK_INTERVAL_MS = 10 * 60 * 1000;

export function useAppUpdate() {
  const [update, setUpdate] = useState<AppUpdate | null>(null);
  const [latestCheck, setLatestCheck] = useState<AppUpdate | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const [installError, setInstallError] = useState<string | null>(null);
  const lastCheck = useRef(0);
  const inFlight = useRef(false);
  const updateRef = useRef<AppUpdate | null>(null);
  updateRef.current = update;

  const check = useCallback(async (force: boolean, manual = false): Promise<AppUpdate | null> => {
    if (inFlight.current) return null;
    const now = Date.now();
    if (!force && now - lastCheck.current < CHECK_INTERVAL_MS) return null;
    lastCheck.current = now;
    inFlight.current = true;
    setChecking(true);
    if (manual) setCheckError(null);
    try {
      const info = await invoke<AppUpdate>("check_for_update");
      setLatestCheck(info);
      if (info.available) {
        setUpdate(info);
        if (manual) setDismissed(false);
      }
      return info;
    } catch (err) {
      if (manual) {
        setCheckError(err instanceof Error ? err.message : String(err));
      }
      // Offline or rate-limited; keep the app usable without a notice.
      return null;
    } finally {
      inFlight.current = false;
      setChecking(false);
    }
  }, []);

  const checkNow = useCallback(() => check(true, true), [check]);

  useEffect(() => {
    void check(true);
  }, [check]);

  useEffect(() => {
    const onFocus = () => {
      if (!updateRef.current) void check(false);
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [check]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let active = true;
    void listen<UpdateProgress>("x1t:update-progress", (payload) => {
      if (!active) return;
      setProgress(payload);
    }).then((fn) => {
      if (active) {
        unlisten = fn;
      } else {
        fn();
      }
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const installUpdate = useCallback(async () => {
    if (installing) return;
    setInstalling(true);
    setInstallError(null);
    setProgress({ stage: "downloading", downloaded: 0, total: null });
    try {
      await invoke("download_and_install_update");
    } catch (err) {
      setInstallError(err instanceof Error ? err.message : String(err));
      setInstalling(false);
    }
  }, [installing]);

  const dismiss = useCallback(() => setDismissed(true), []);

  return {
    update,
    latestCheck,
    checking,
    checkError,
    dismissed,
    dismiss,
    installing,
    progress,
    installError,
    checkNow,
    installUpdate,
  };
}

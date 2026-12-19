"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@/lib/tauri";

export interface AppPrefs {
  close_to_tray: boolean;
  start_with_windows: boolean;
  always_on_top: boolean;
  start_minimized: boolean;
}

const DEFAULT_PREFS: AppPrefs = {
  close_to_tray: true,
  start_with_windows: false,
  always_on_top: false,
  start_minimized: false,
};

export interface UseAppPrefsResult {
  prefs: AppPrefs;
  available: boolean;
  busy: boolean;
  error: string | null;
  setCloseToTray: (next: boolean) => void;
  setStartWithWindows: (next: boolean) => void;
  setAlwaysOnTop: (next: boolean) => void;
  setStartMinimized: (next: boolean) => void;
}

export function useAppPrefs(): UseAppPrefsResult {
  const [prefs, setPrefs] = useState<AppPrefs>(DEFAULT_PREFS);
  const [available, setAvailable] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const prefsRef = useRef<AppPrefs>(DEFAULT_PREFS);
  const mountedRef = useRef(true);
  const loadedRef = useRef(false);
  const inFlightRef = useRef(0);

  const commit = useCallback((next: AppPrefs) => {
    prefsRef.current = next;
    setPrefs(next);
  }, []);

  const patch = useCallback(
    (key: keyof AppPrefs, value: boolean) => {
      const next = { ...prefsRef.current };
      next[key] = value;
      commit(next);
    },
    [commit]
  );

  useEffect(() => {
    mountedRef.current = true;
    if (loadedRef.current) {
      return () => {
        mountedRef.current = false;
      };
    }
    loadedRef.current = true;

    inFlightRef.current += 1;
    setBusy(true);

    invoke<AppPrefs>("get_app_prefs")
      .then((loaded) => {
        if (!mountedRef.current) return;
        commit(loaded);
        setAvailable(true);
      })
      .catch(() => {
        if (!mountedRef.current) return;
        setAvailable(false);
      })
      .finally(() => {
        inFlightRef.current = Math.max(0, inFlightRef.current - 1);
        if (mountedRef.current) setBusy(inFlightRef.current > 0);
      });

    return () => {
      mountedRef.current = false;
    };
  }, [commit]);

  const run = useCallback(
    async (
      cmd:
        | "set_close_to_tray"
        | "set_start_with_windows"
        | "set_always_on_top"
        | "set_start_minimized",
      key: keyof AppPrefs,
      next: boolean,
      failureMessage: string
    ) => {
      const previous = prefsRef.current[key];
      if (previous === next) return;

      patch(key, next);
      setError(null);

      inFlightRef.current += 1;
      setBusy(true);
      try {
        const result = await invoke<AppPrefs>(cmd, { enabled: next });
        if (mountedRef.current) commit(result);
      } catch {
        if (mountedRef.current) {
          patch(key, previous);
          setError(failureMessage);
        }
      } finally {
        inFlightRef.current = Math.max(0, inFlightRef.current - 1);
        if (mountedRef.current) setBusy(inFlightRef.current > 0);
      }
    },
    [commit, patch]
  );

  const setCloseToTray = useCallback(
    (next: boolean) => {
      void run(
        "set_close_to_tray",
        "close_to_tray",
        next,
        "Could not update the close-to-tray setting."
      );
    },
    [run]
  );

  const setStartWithWindows = useCallback(
    (next: boolean) => {
      void run(
        "set_start_with_windows",
        "start_with_windows",
        next,
        "Could not update the Windows startup entry."
      );
    },
    [run]
  );

  const setAlwaysOnTop = useCallback(
    (next: boolean) => {
      void run(
        "set_always_on_top",
        "always_on_top",
        next,
        "Could not update the always-on-top setting."
      );
    },
    [run]
  );

  const setStartMinimized = useCallback(
    (next: boolean) => {
      void run(
        "set_start_minimized",
        "start_minimized",
        next,
        "Could not update the start-minimized setting."
      );
    },
    [run]
  );

  return {
    prefs,
    available,
    busy,
    error,
    setCloseToTray,
    setStartWithWindows,
    setAlwaysOnTop,
    setStartMinimized,
  };
}

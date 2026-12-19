"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@/lib/tauri";
import type { CreditStatus } from "./types";

export interface CreditsApi {
  status: CreditStatus | null;
  resetAtMs: number | null;
  refresh: () => Promise<void>;
  redeem: (code: string) => Promise<number>;
  applyStatus: (status: CreditStatus) => void;
}

export function formatCountdown(seconds: number): string {
  const total = Math.max(0, Math.floor(seconds));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  return `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

export function useCountdown(
  resetAtMs: number | null,
  active: boolean,
  onZero?: () => void
): number {
  const compute = useCallback(
    () => (resetAtMs === null ? 0 : Math.max(0, Math.ceil((resetAtMs - Date.now()) / 1000))),
    [resetAtMs]
  );
  const [secondsLeft, setSecondsLeft] = useState<number>(compute);
  const zeroFiredRef = useRef(false);
  const onZeroRef = useRef(onZero);
  onZeroRef.current = onZero;

  useEffect(() => {
    zeroFiredRef.current = false;
    setSecondsLeft(compute());
  }, [compute]);

  useEffect(() => {
    if (!active || resetAtMs === null) return;
    let timer: number | null = null;

    const tick = () => {
      const next = Math.max(0, Math.ceil((resetAtMs - Date.now()) / 1000));
      setSecondsLeft(next);
      if (next === 0 && !zeroFiredRef.current) {
        zeroFiredRef.current = true;
        onZeroRef.current?.();
      }
    };

    const start = () => {
      tick();
      if (timer === null) timer = window.setInterval(tick, 1000);
    };

    const stop = () => {
      if (timer !== null) {
        window.clearInterval(timer);
        timer = null;
      }
    };

    const onVisibility = () => {
      if (document.visibilityState === "visible") start();
      else stop();
    };

    if (document.visibilityState === "visible") start();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      stop();
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [active, resetAtMs]);

  return secondsLeft;
}

export function useCredits(active = true): CreditsApi {
  const [status, setStatus] = useState<CreditStatus | null>(null);
  const [resetAtMs, setResetAtMs] = useState<number | null>(null);

  const applyStatus = useCallback((next: CreditStatus) => {
    setStatus(next);
    setResetAtMs(Date.now() + Math.max(0, Math.floor(next.seconds_until_reset)) * 1000);
  }, []);

  const refresh = useCallback(async () => {
    try {
      const next = await invoke<CreditStatus>("fps_credit_status");
      applyStatus(next);
    } catch {
      // Keep prior state; the badge shows a placeholder while status is null.
    }
  }, [applyStatus]);

  const redeem = useCallback(
    async (code: string): Promise<number> => {
      const res = await invoke<{ credits_added: number; status: CreditStatus }>(
        "fps_credit_redeem",
        { code }
      );
      applyStatus(res.status);
      return res.credits_added;
    },
    [applyStatus]
  );

  useEffect(() => {
    void refresh();
  }, [refresh]);

  useEffect(() => {
    if (!active) return;
    const onFocus = () => {
      void refresh();
    };
    const onVisibility = () => {
      if (document.visibilityState === "visible") void refresh();
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [active, refresh]);

  return { status, resetAtMs, refresh, redeem, applyStatus };
}

"use client";

import { Coins } from "lucide-react";
import type { Lang } from "@/lib/theme";
import { formatCountdown, useCountdown, type CreditsApi } from "./useCredits";

const COPY = {
  en: {
    daily: "Daily",
    purchased: "Purchased",
    resetsIn: "Resets in",
    credits: "Credits",
    resetAt: "Reset at",
    in: "in",
    empty: "Drained",
  },
  th: {
    daily: "รายวัน",
    purchased: "ซื้อเพิ่ม",
    resetsIn: "รีเซ็ตใน",
    credits: "เครดิต",
    resetAt: "รีเซ็ตเมื่อ",
    in: "อีก",
    empty: "หมด",
  },
} as const;

export function CreditBadge({
  credits,
  active = true,
  onOpen,
  lang,
}: {
  credits: Pick<CreditsApi, "status" | "resetAtMs" | "refresh">;
  active?: boolean;
  onOpen: () => void;
  lang: Lang;
}) {
  const t = COPY[lang];
  const { status, resetAtMs, refresh } = credits;
  const secondsLeft = useCountdown(resetAtMs, active, refresh);

  const daily = status?.daily_remaining ?? 0;
  const allowance = status?.daily_allowance ?? 0;
  const purchased = status?.purchased_credits ?? 0;
  const total = daily + purchased;
  const pct = allowance > 0 ? Math.max(0, Math.min(100, (daily / allowance) * 100)) : 0;

  let barColor = "var(--muted)";
  let iconClass = "text-[var(--muted)]";
  let borderClass = "border-[var(--border)]";

  if (status) {
    if (pct > 50) {
      barColor = "var(--success)";
      iconClass = "text-[var(--success)]";
    } else if (pct > 20) {
      barColor = "#f59e0b";
      iconClass = "text-amber-400";
    } else if (pct > 0) {
      barColor = "var(--danger)";
      iconClass = "text-[var(--danger)]";
    } else {
      barColor = "var(--muted)";
      iconClass = "text-[var(--muted)]";
      if (total === 0) {
        borderClass = "border-[var(--danger)]/45";
      }
    }
  }

  return (
    <button
      type="button"
      onClick={onOpen}
      aria-label={
        status
          ? `${t.credits}: ${daily}/${allowance}, ${t.purchased}: ${purchased}`
          : t.credits
      }
      title={
        status
          ? `${t.daily}: ${daily}/${allowance} · ${t.purchased}: ${purchased} · ${t.resetAt} ${status.reset_at} (${t.in} ${formatCountdown(secondsLeft)})`
          : undefined
      }
      className={`group inline-flex min-w-[190px] max-w-full flex-col justify-center gap-1 rounded-[10px] border bg-[var(--surface)] px-3 py-1.5 text-left text-xs font-medium text-[var(--text2)] transition-[border-color,color,transform] duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98] ${borderClass}`}
    >
      {status ? (
        <>
          <div className="flex w-full items-center justify-between gap-2.5 leading-none">
            <span className="inline-flex items-center gap-1.5 tabular-nums">
              <Coins className={`h-3.5 w-3.5 shrink-0 transition-colors duration-300 ${iconClass}`} />
              <span className={pct === 0 && total === 0 ? "text-[var(--danger)]" : "text-[var(--text)]"}>
                {daily}/{allowance}
              </span>
              {purchased > 0 && (
                <span className="rounded bg-[var(--raised)] px-1 py-0.5 text-[0.625rem] font-semibold text-[var(--accent-light)]">
                  +{purchased}
                </span>
              )}
            </span>
            <span className="text-[0.625rem] tabular-nums text-[var(--muted)]">
              {pct === 0 && total === 0 ? t.empty : formatCountdown(secondsLeft)}
            </span>
          </div>

          <div
            role="progressbar"
            aria-valuenow={Math.round(pct)}
            aria-valuemin={0}
            aria-valuemax={100}
            className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--raised)] ring-1 ring-inset ring-black/15"
          >
            <div
              className="h-full rounded-full transition-[width,background-color] duration-300 ease-[cubic-bezier(0.16,1,0.3,1)]"
              style={{
                width: `${pct}%`,
                backgroundColor: barColor,
              }}
            />
          </div>
        </>
      ) : (
        <span className="inline-flex h-6 items-center gap-1.5">
          <Coins className="h-3.5 w-3.5 text-[var(--muted)]" />
          <span>{t.credits}: —</span>
        </span>
      )}
    </button>
  );
}

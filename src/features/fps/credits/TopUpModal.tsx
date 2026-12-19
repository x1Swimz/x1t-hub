"use client";

import { useEffect, useState, type FormEvent } from "react";
import { X } from "lucide-react";
import { invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";
import { formatCountdown, useCountdown, type CreditsApi } from "./useCredits";
import type { CreditPackage } from "./types";

const COPY = {
  en: {
    topUpTitle: "Top up credits",
    topUpSub: "Credits apply to FPS patches only. 1 credit per patch, 10 per watch-folder patch.",
    daily: "Daily",
    purchased: "Purchased",
    resetsIn: "Resets in",
    packagesTitle: "Credit packages",
    credits: "credits",
    paymentNote: "Online checkout is not connected yet. Paste a license key below.",
    redeemTitle: "Redeem code / license key",
    redeemPlaceholder: "X1T1.…",
    redeemBtn: "Redeem",
    redeeming: "Redeeming…",
    redeemSuccess: "credits added",
    invalidCode: "Invalid license key.",
    codeUsed: "This license key has already been used.",
    noActivity: "No credit activity yet.",
    close: "Close",
  },
  th: {
    topUpTitle: "เติมเครดิต",
    topUpSub:
      "เครดิตใช้กับ FPS Patcher เท่านั้น 1 เครดิตต่อการแพตช์ และ 10 เครดิตต่อการแพตช์อัตโนมัติ",
    daily: "รายวัน",
    purchased: "ซื้อเพิ่ม",
    resetsIn: "รีเซ็ตใน",
    packagesTitle: "แพ็กเกจเครดิต",
    credits: "เครดิต",
    paymentNote: "ระบบชำระเงินออนไลน์ยังไม่เชื่อมต่อ กรอกคีย์ไลเซนส์ด้านล่าง",
    redeemTitle: "แลกรหัส / คีย์ไลเซนส์",
    redeemPlaceholder: "X1T1.…",
    redeemBtn: "แลกรหัส",
    redeeming: "กำลังแลก…",
    redeemSuccess: "เครดิตถูกเพิ่มแล้ว",
    invalidCode: "คีย์ไลเซนส์ไม่ถูกต้อง",
    codeUsed: "คีย์ไลเซนส์นี้ถูกใช้แล้ว",
    noActivity: "ยังไม่มีประวัติเครดิต",
    close: "ปิด",
  },
} as const;

export function TopUpModal({
  open,
  onClose,
  credits,
  lang,
}: {
  open: boolean;
  onClose: () => void;
  credits: CreditsApi;
  lang: Lang;
}) {
  const t = COPY[lang];
  const [packages, setPackages] = useState<CreditPackage[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [success, setSuccess] = useState<number | null>(null);
  const [rendered, setRendered] = useState(open);
  const [visible, setVisible] = useState(false);

  const { status, resetAtMs, refresh } = credits;
  const secondsLeft = useCountdown(resetAtMs, open, refresh);

  useEffect(() => {
    if (open) {
      setRendered(true);
      let raf2 = 0;
      const raf1 = window.requestAnimationFrame(() => {
        raf2 = window.requestAnimationFrame(() => setVisible(true));
      });
      return () => {
        window.cancelAnimationFrame(raf1);
        if (raf2) window.cancelAnimationFrame(raf2);
      };
    }
    setVisible(false);
    const timer = window.setTimeout(() => setRendered(false), 100);
    return () => window.clearTimeout(timer);
  }, [open]);

  useEffect(() => {
    if (!rendered) {
      setSelectedId(null);
      setError(null);
      setSuccess(null);
      setCode("");
      setBusy(false);
    }
  }, [rendered]);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    invoke<CreditPackage[]>("fps_credit_packages")
      .then((list) => {
        if (!cancelled) setPackages(Array.isArray(list) ? list : []);
      })
      .catch(() => {
        if (!cancelled) setPackages([]);
      });
    return () => {
      cancelled = true;
    };
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  if (!rendered) return null;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const value = code.trim();
    if (!value || busy) return;
    setBusy(true);
    setError(null);
    setSuccess(null);
    try {
      const added = await credits.redeem(value);
      setSuccess(added);
      setCode("");
    } catch (err) {
      const msg = typeof err === "string" ? err : String(err);
      setError(msg === "INVALID_CODE" ? t.invalidCode : msg === "CODE_ALREADY_USED" ? t.codeUsed : msg);
    } finally {
      setBusy(false);
    }
  }

  const transactions = status?.transactions.slice(0, 5) ?? [];

  const transitionStyle = {
    transitionDuration: visible ? "180ms" : "100ms",
    transitionTimingFunction: visible ? "var(--ease-out-expo)" : "ease-in",
  };

  return (
    <div
      style={transitionStyle}
      className={`fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 transition-opacity ${
        visible ? "opacity-100" : "pointer-events-none opacity-0"
      }`}
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t.topUpTitle}
        style={transitionStyle}
        className={`max-h-[85vh] w-full max-w-lg overflow-y-auto rounded-[14px] border border-[var(--border)] bg-[var(--surface)] transition-[opacity,transform] ${
          visible ? "scale-100 opacity-100" : "scale-[0.97] opacity-0"
        }`}
      >
        <div className="flex items-start justify-between gap-3 border-b border-[var(--border)] px-4 py-3">
          <div>
            <h2 className="text-sm font-semibold text-[var(--text)]">{t.topUpTitle}</h2>
            <p className="mt-1 text-[0.6875rem] text-[var(--muted)]">{t.topUpSub}</p>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={t.close}
            className="inline-flex h-8 w-8 items-center justify-center rounded-[8px] text-[var(--muted)] transition hover:bg-[var(--raised)] hover:text-[var(--text)] active:scale-[0.98]"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="flex flex-wrap items-center gap-x-4 gap-y-1 border-b border-[var(--border)] px-4 py-2.5 text-xs text-[var(--text2)]">
          <span>
            {t.daily}: {status ? `${status.daily_remaining}/${status.daily_allowance}` : "—"}
          </span>
          <span>
            {t.purchased}: {status ? status.purchased_credits : "—"}
          </span>
          <span className="tabular-nums text-[var(--muted)]">
            {t.resetsIn} {status ? formatCountdown(secondsLeft) : "—"}
          </span>
        </div>

        <div className="space-y-4 px-4 py-4">
          <section className="space-y-2">
            <h3 className="text-xs font-semibold text-[var(--text2)]">{t.packagesTitle}</h3>
            <div className="grid gap-2 sm:grid-cols-3">
              {packages.map((pkg) => {
                const selected = selectedId === pkg.id;
                return (
                  <button
                    key={pkg.id}
                    type="button"
                    onClick={() => setSelectedId(pkg.id)}
                    className={`rounded-[10px] border px-3 py-2.5 text-left transition duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] active:scale-[0.98] ${
                      selected
                        ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)]"
                        : "border-[var(--border)] bg-[var(--raised)] hover:border-[var(--muted)]"
                    }`}
                  >
                    <div className="text-xs font-semibold text-[var(--text)]">{pkg.name}</div>
                    <div className="mt-0.5 text-[0.6875rem] text-[var(--text2)]">
                      {pkg.credits} {t.credits}
                    </div>
                    <div className="mt-1 text-xs font-semibold tabular-nums text-[var(--accent-light)]">
                      ฿{pkg.price_thb}
                    </div>
                  </button>
                );
              })}
            </div>
            <p className="text-[0.6875rem] leading-relaxed text-[var(--muted)]">{t.paymentNote}</p>
          </section>

          <section className="space-y-2 border-t border-[var(--border)] pt-3">
            <h3 className="text-xs font-semibold text-[var(--text2)]">{t.redeemTitle}</h3>
            <form onSubmit={onSubmit} className="space-y-2">
              <input
                type="text"
                value={code}
                onChange={(event) => setCode(event.target.value)}
                aria-label={t.redeemTitle}
                placeholder={t.redeemPlaceholder}
                spellCheck={false}
                disabled={busy}
                className="w-full rounded-[10px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 font-mono text-xs text-[var(--text)] outline-none placeholder:text-[var(--muted)] focus:border-[var(--accent-dim-border)] disabled:opacity-60"
              />
              <button
                type="submit"
                disabled={busy || code.trim().length === 0}
                className="inline-flex h-9 items-center gap-1.5 rounded-[10px] border border-[var(--accent-dim-border)] bg-[var(--accent-dim)] px-3 text-xs font-semibold text-[var(--accent-light)] transition duration-150 ease-[cubic-bezier(0.16,1,0.3,1)] hover:bg-[var(--accent)] hover:text-white active:scale-[0.98] disabled:opacity-50"
              >
                {busy ? t.redeeming : t.redeemBtn}
              </button>
            </form>
            {error && <p className="x1t-shake text-[0.6875rem] text-[var(--danger)]">{error}</p>}
            {success !== null && (
              <p className="x1t-pop origin-left text-[0.6875rem] text-[var(--success)]">
                +{success} {t.redeemSuccess}
              </p>
            )}
          </section>

          <section className="space-y-1.5 border-t border-[var(--border)] pt-3">
            {transactions.length === 0 ? (
              <p className="text-[0.6875rem] text-[var(--muted)]">{t.noActivity}</p>
            ) : (
              transactions.map((tx, index) => (
                <div
                  key={`${tx.timestamp}-${index}`}
                  className="flex items-center justify-between gap-3 text-[0.6875rem]"
                >
                  <span className="min-w-0 flex-1 truncate text-[var(--text2)]">{tx.note}</span>
                  <span className="shrink-0 tabular-nums text-[var(--muted)]">
                    {tx.timestamp.slice(0, 19).replace("T", " ")}
                  </span>
                  <span
                    className={`w-12 shrink-0 text-right font-semibold tabular-nums ${
                      tx.amount >= 0 ? "text-[var(--success)]" : "text-[var(--danger)]"
                    }`}
                  >
                    {tx.amount > 0 ? `+${tx.amount}` : tx.amount}
                  </span>
                </div>
              ))
            )}
          </section>
        </div>
      </div>
    </div>
  );
}

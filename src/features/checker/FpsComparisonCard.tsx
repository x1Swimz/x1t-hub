"use client";

import { useEffect, useMemo, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronUp,
  GitCompare,
  Link2,
  Link2Off,
  Trash2,
} from "lucide-react";
import type { CheckerResult } from "./CheckerTab";
import {
  evaluateComparisonVerdicts,
  extractCheckerPostMetrics,
  FPS_FEEDBACK_CHANGE_EVENT,
  loadMergedFpsPatchRuns,
  readSavedComparisons,
  saveComparison,
  deleteComparison,
  type FeedbackComparison,
  type FpsPatchRunRecord,
  type MetricVerdict,
} from "@/features/hub/feedbackLoop";
import type { Lang } from "@/lib/theme";

const COPY = {
  en: {
    title: "Pre vs. Post Upload Feedback Loop",
    sub: "Compare your FPS Patcher settings against TikTok Checker stream retention.",
    selectRun: "Patch run",
    saveLink: "Save Link",
    updateLink: "Update Link",
    linked: "Linked",
    unlink: "Unlink",
    emptyTitle: "No FPS Patcher runs recorded yet",
    emptySub: "Patch a video in FPS Patcher to compare strategy, profile, and readiness score against TikTok output.",
    preTitle: "Pre-Upload (FPS Patcher)",
    postTitle: "Post-Upload (TikTok Checker)",
    file: "File",
    strategy: "Strategy",
    profile: "Profile",
    readiness: "Readiness",
    targetFps: "Target FPS",
    targetBitrate: "Target Bitrate",
    vqScore: "VQ Score",
    hevcTier: "HEVC Tier",
    fps60: "60fps Retention",
    bitrate: "Bitrate",
    retained: "Retained",
    degraded: "Degraded",
    unknown: "N/A",
    missingHevc: "Missing",
    savedHistory: "Saved Comparisons",
    noSaved: "No saved comparisons yet.",
    legacyScore: "Legacy record",
    deleteLink: "Remove saved comparison",
  },
  th: {
    title: "เปรียบเทียบ Pre-Upload vs. Post-Upload",
    sub: "เทียบการตั้งค่า FPS Patcher ก่อนอัปโหลดกับผลลัพธ์จริงบน TikTok",
    selectRun: "งานแพตช์",
    saveLink: "บันทึกลิงก์ผล",
    updateLink: "อัปเดตผล",
    linked: "บันทึกแล้ว",
    unlink: "ยกเลิก",
    emptyTitle: "ยังไม่มีประวัติการแพตช์ใน FPS Patcher",
    emptySub: "ลองแพตช์วิดีโอในแท็บ FPS Patcher เพื่อนำกลยุทธ์ โปรไฟล์ และคะแนนความพร้อมมาเทียบกับผล TikTok",
    preTitle: "ก่อนอัปโหลด (FPS Patcher)",
    postTitle: "หลังอัปโหลด (TikTok Checker)",
    file: "ไฟล์",
    strategy: "กลยุทธ์",
    profile: "โปรไฟล์",
    readiness: "ความพร้อม",
    targetFps: "Target FPS",
    targetBitrate: "บิตเรตเป้าหมาย",
    vqScore: "VQ Score",
    hevcTier: "HEVC Tier",
    fps60: "การคงค่า 60fps",
    bitrate: "บิตเรตจริง",
    retained: "ผ่าน / คงเดิม",
    degraded: "ถูกลดทอน",
    unknown: "ไม่มีข้อมูล",
    missingHevc: "ไม่พบ",
    savedHistory: "ประวัติการเปรียบเทียบ",
    noSaved: "ยังไม่มีคู่เปรียบเทียบที่บันทึกไว้",
    legacyScore: "ประวัติเดิม",
    deleteLink: "ลบคู่เปรียบเทียบ",
  },
} as const;

function VerdictBadge({ verdict, lang }: { verdict: MetricVerdict; lang: Lang }) {
  const t = COPY[lang];
  const label =
    verdict === "retained" ? t.retained : verdict === "degraded" ? t.degraded : t.unknown;
  const tone =
    verdict === "retained"
      ? "border-[var(--border)] bg-[var(--raised)] text-[var(--success)]"
      : verdict === "degraded"
        ? "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--danger)]"
        : "border-[var(--border)] bg-[var(--raised)] text-[var(--muted)]";

  return (
    <span className={`inline-flex items-center rounded-full border px-2 py-0.5 text-[0.6875rem] font-medium ${tone}`}>
      {label}
    </span>
  );
}

function fmtShortDate(iso: string): string {
  if (!iso) return "-";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso.slice(0, 16).replace("T", " ");
  return d.toLocaleDateString(undefined, { month: "short", day: "numeric" }) +
    " " +
    d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

export function FpsComparisonCard({
  data,
  sourceUrl,
  lang,
}: {
  data: CheckerResult;
  sourceUrl: string;
  lang: Lang;
}) {
  const t = COPY[lang];
  const [runs, setRuns] = useState<FpsPatchRunRecord[]>([]);
  const [savedLinks, setSavedLinks] = useState<FeedbackComparison[]>([]);
  const [selectedRunId, setSelectedRunId] = useState<string>("");
  const [showSaved, setShowSaved] = useState(false);

  const postMetrics = useMemo(
    () => extractCheckerPostMetrics(data, sourceUrl),
    [data, sourceUrl]
  );

  useEffect(() => {
    let active = true;
    const refreshRuns = () => {
      void loadMergedFpsPatchRuns().then((loaded) => {
        if (active) setRuns(loaded);
      });
    };
    refreshRuns();
    setSavedLinks(readSavedComparisons());

    window.addEventListener(FPS_FEEDBACK_CHANGE_EVENT, refreshRuns);
    return () => {
      active = false;
      window.removeEventListener(FPS_FEEDBACK_CHANGE_EVENT, refreshRuns);
    };
  }, []);

  const linkedForCurrent = useMemo(() => {
    const vid = postMetrics.videoId.trim();
    if (!vid) return null;
    return savedLinks.find((item) => item.postMetrics.videoId === vid) ?? null;
  }, [savedLinks, postMetrics.videoId]);

  const selectableRuns = useMemo(() => {
    if (!linkedForCurrent) return runs;
    const exists = runs.some((r) => r.id === linkedForCurrent.patchRun.id);
    return exists ? runs : [linkedForCurrent.patchRun, ...runs];
  }, [runs, linkedForCurrent]);

  useEffect(() => {
    if (linkedForCurrent) {
      setSelectedRunId(linkedForCurrent.patchRun.id);
      return;
    }
    if (selectableRuns.length === 0) {
      setSelectedRunId("");
      return;
    }
    if (!selectableRuns.some((r) => r.id === selectedRunId)) {
      setSelectedRunId(selectableRuns[0].id);
    }
  }, [linkedForCurrent, selectableRuns, selectedRunId]);

  const selectedRun =
    selectableRuns.find((r) => r.id === selectedRunId) ?? selectableRuns[0] ?? null;

  const verdicts = useMemo(
    () => (selectedRun ? evaluateComparisonVerdicts(selectedRun, postMetrics) : null),
    [selectedRun, postMetrics]
  );

  const isExactLinked =
    Boolean(linkedForCurrent && selectedRun && linkedForCurrent.patchRun.id === selectedRun.id);

  function handleSaveLink() {
    if (!selectedRun || !verdicts) return;
    const comparisonId = postMetrics.videoId
      ? `vid:${postMetrics.videoId}`
      : `vid:${selectedRun.id}:${postMetrics.checkedAt}`;
    const updated = saveComparison({
      id: comparisonId,
      linkedAt: new Date().toISOString(),
      patchRun: selectedRun,
      postMetrics,
      verdicts,
    });
    setSavedLinks(updated);
  }

  function handleDeleteLink(id: string) {
    setSavedLinks(deleteComparison(id));
  }

  const observedFps = postMetrics.hevcFps ?? postMetrics.bestFps;
  const observedBitrate = postMetrics.hevcBitrateMbps ?? postMetrics.bestBitrateMbps;

  return (
    <section className="x1t-enter rounded-[14px] border border-[var(--border)] bg-[var(--surface)] p-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="flex items-center gap-2 text-sm font-semibold text-[var(--text)]">
            <GitCompare className="h-4 w-4 text-[var(--accent-light)]" />
            <span>{t.title}</span>
            {linkedForCurrent && (
              <span className="inline-flex items-center gap-1 rounded-full border border-[var(--border)] bg-[var(--raised)] px-2 py-0.5 text-[0.6875rem] font-medium text-[var(--success)]">
                <Check className="h-3 w-3" />
                {t.linked}
              </span>
            )}
          </div>
          <p className="mt-0.5 text-xs text-[var(--muted)]">{t.sub}</p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {selectableRuns.length > 0 && (
            <label className="flex items-center gap-1.5 text-xs text-[var(--muted)]">
              <span className="hidden sm:inline">{t.selectRun}:</span>
              <select
                value={selectedRun?.id ?? ""}
                onChange={(e) => setSelectedRunId(e.target.value)}
                aria-label={t.selectRun}
                className="h-8 max-w-[260px] rounded-[9px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text)] focus:border-[var(--accent-light)] focus:outline-none"
              >
                {selectableRuns.map((run) => (
                  <option key={run.id} value={run.id}>
                    {run.fileName} · {run.strategy} ({fmtShortDate(run.timestamp)})
                  </option>
                ))}
              </select>
            </label>
          )}

          {selectedRun && (
            <button
              type="button"
              onClick={handleSaveLink}
              className={`inline-flex h-8 items-center gap-1.5 rounded-[9px] border px-3 text-xs font-medium transition active:scale-[0.98] ${
                isExactLinked
                  ? "border-[var(--border)] bg-[var(--raised)] text-[var(--success)] hover:border-[var(--muted)]"
                  : "border-[var(--accent-dim-border)] bg-[var(--accent-dim)] text-[var(--accent-light)] hover:bg-[var(--accent)] hover:text-white"
              }`}
            >
              <Link2 className="h-3.5 w-3.5" />
              {isExactLinked ? t.linked : linkedForCurrent ? t.updateLink : t.saveLink}
            </button>
          )}

          {linkedForCurrent && (
            <button
              type="button"
              onClick={() => handleDeleteLink(linkedForCurrent.id)}
              className="inline-flex h-8 items-center gap-1 rounded-[9px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--danger)] active:scale-[0.98]"
            >
              <Link2Off className="h-3.5 w-3.5" />
              {t.unlink}
            </button>
          )}
        </div>
      </div>

      {!selectedRun || !verdicts ? (
        <div className="mt-3 rounded-[10px] border border-dashed border-[var(--border)] bg-[var(--raised)]/50 px-3.5 py-3 text-xs">
          <div className="font-medium text-[var(--text2)]">{t.emptyTitle}</div>
          <div className="mt-0.5 text-[var(--muted)]">{t.emptySub}</div>
        </div>
      ) : (
        <div className="mt-3 grid gap-3 md:grid-cols-2">
          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
            <div className="mb-2 flex items-center justify-between text-xs font-semibold text-[var(--text)]">
              <span>{t.preTitle}</span>
              <span className="font-normal tabular-nums text-[var(--muted)]">
                {fmtShortDate(selectedRun.timestamp)}
              </span>
            </div>
            <dl className="grid grid-cols-2 gap-x-3 gap-y-2 text-xs">
              <div>
                <dt className="text-[var(--muted)]">{t.file}</dt>
                <dd className="truncate font-medium text-[var(--text)]" title={selectedRun.outputPath || selectedRun.fileName}>
                  {selectedRun.fileName}
                </dd>
              </div>
              <div>
                <dt className="text-[var(--muted)]">{t.strategy}</dt>
                <dd className="font-mono text-[var(--text)]">{selectedRun.strategy}</dd>
              </div>
              <div>
                <dt className="text-[var(--muted)]">{t.profile}</dt>
                <dd className="uppercase text-[var(--text)]">{selectedRun.platformProfile}</dd>
              </div>
              <div>
                <dt className="text-[var(--muted)]">{t.readiness}</dt>
                <dd className="font-semibold tabular-nums text-[var(--text)]">
                  {selectedRun.preUploadReadinessScore !== null
                    ? `${selectedRun.preUploadReadinessScore}/100`
                    : t.legacyScore}
                </dd>
              </div>
              <div>
                <dt className="text-[var(--muted)]">{t.targetFps}</dt>
                <dd className="tabular-nums text-[var(--text2)]">
                  {selectedRun.targetFps !== null ? `${selectedRun.targetFps} fps` : "-"}
                </dd>
              </div>
              <div>
                <dt className="text-[var(--muted)]">{t.targetBitrate}</dt>
                <dd className="tabular-nums text-[var(--text2)]">
                  {selectedRun.targetBitrateMbps !== null
                    ? `${selectedRun.targetBitrateMbps} Mbps`
                    : "-"}
                </dd>
              </div>
            </dl>
          </div>

          <div className="rounded-[10px] border border-[var(--border)] bg-[var(--raised)] p-3">
            <div className="mb-2 flex items-center justify-between text-xs font-semibold text-[var(--text)]">
              <span>{t.postTitle}</span>
              <span className="font-normal tabular-nums text-[var(--muted)]">
                {postMetrics.healthScore}/100
              </span>
            </div>
            <div className="space-y-2 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="text-[var(--muted)]">{t.vqScore}</span>
                <div className="flex items-center gap-2">
                  <span className="font-semibold tabular-nums text-[var(--text)]">
                    {postMetrics.vqScore !== null ? postMetrics.vqScore.toFixed(2) : "-"}
                  </span>
                  <VerdictBadge verdict={verdicts.vq} lang={lang} />
                </div>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-[var(--muted)]">{t.hevcTier}</span>
                <div className="flex items-center gap-2">
                  <span className="font-semibold tabular-nums text-[var(--text)]">
                    {postMetrics.hasHevc
                      ? postMetrics.hevcResolution || "HEVC"
                      : t.missingHevc}
                  </span>
                  <VerdictBadge verdict={verdicts.hevc} lang={lang} />
                </div>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-[var(--muted)]">{t.fps60}</span>
                <div className="flex items-center gap-2">
                  <span className="font-semibold tabular-nums text-[var(--text)]">
                    {observedFps !== null ? `${observedFps} fps` : "-"}
                  </span>
                  <VerdictBadge verdict={verdicts.fps60} lang={lang} />
                </div>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="text-[var(--muted)]">{t.bitrate}</span>
                <div className="flex items-center gap-2">
                  <span className="font-semibold tabular-nums text-[var(--text)]">
                    {observedBitrate !== null ? `${observedBitrate} Mbps` : "-"}
                  </span>
                  <VerdictBadge verdict={verdicts.bitrate} lang={lang} />
                </div>
              </div>
            </div>
          </div>
        </div>
      )}

      {savedLinks.length > 0 && (
        <div className="mt-3 border-t border-[var(--border)] pt-2.5">
          <button
            type="button"
            onClick={() => setShowSaved((v) => !v)}
            className="inline-flex items-center gap-1.5 text-xs font-medium text-[var(--text2)] hover:text-[var(--text)]"
          >
            {showSaved ? <ChevronUp className="h-3.5 w-3.5" /> : <ChevronDown className="h-3.5 w-3.5" />}
            <span>
              {t.savedHistory} ({savedLinks.length})
            </span>
          </button>

          {showSaved && (
            <ul className="mt-2 space-y-1.5">
              {savedLinks.slice(0, 5).map((item) => (
                <li
                  key={item.id}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[9px] border border-[var(--border)] bg-[var(--raised)] px-3 py-2 text-xs"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-mono font-medium text-[var(--text)]">
                        {item.patchRun.strategy}
                      </span>
                      <span className="text-[var(--muted)]">→</span>
                      <span className="truncate text-[var(--text2)]">
                        @{item.postMetrics.authorHandle || item.postMetrics.videoId || "tiktok"}
                      </span>
                    </div>
                    <div className="mt-0.5 flex flex-wrap gap-3 tabular-nums text-[0.6875rem] text-[var(--muted)]">
                      <span>
                        {t.readiness}:{" "}
                        {item.patchRun.preUploadReadinessScore !== null
                          ? `${item.patchRun.preUploadReadinessScore}/100`
                          : "-"}
                      </span>
                      <span>
                        VQ:{" "}
                        {item.postMetrics.vqScore !== null
                          ? item.postMetrics.vqScore.toFixed(1)
                          : "-"}
                      </span>
                      <span>HEVC: {item.postMetrics.hasHevc ? "Yes" : "No"}</span>
                      <span>
                        FPS:{" "}
                        {(item.postMetrics.hevcFps ?? item.postMetrics.bestFps) !== null
                          ? `${item.postMetrics.hevcFps ?? item.postMetrics.bestFps}`
                          : "-"}
                      </span>
                    </div>
                  </div>
                  <button
                    type="button"
                    onClick={() => handleDeleteLink(item.id)}
                    aria-label={t.deleteLink}
                    title={t.deleteLink}
                    className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-md border border-[var(--border)] text-[var(--muted)] transition hover:border-[var(--accent-dim-border)] hover:text-[var(--danger)]"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
    </section>
  );
}

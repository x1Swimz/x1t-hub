"use client";

import { useEffect, useState } from "react";
import { Check, Copy, Layers, Pencil, Plus, Trash2, X } from "lucide-react";
import type { OverlayConfig } from "./OverlayTab";
import { invoke } from "@/lib/tauri";
import type { Lang } from "@/lib/theme";

export interface OverlayProfile {
  id: string;
  name: string;
  updated_at: string;
  config: OverlayConfig;
}

export interface OverlayProfilesPayload {
  active_profile_id: string;
  profiles: OverlayProfile[];
  config: OverlayConfig;
}

const COPY = {
  en: {
    profile: "Profile",
    newBtn: "New",
    dupBtn: "Duplicate",
    renameBtn: "Rename",
    deleteBtn: "Delete",
    create: "Create",
    save: "Save",
    cancel: "Cancel",
    namePlaceholder: "Profile name (e.g. Valorant)",
    templateLabel: "Template",
    tplCurrent: "From current settings",
    tplDefault: "Standard Default",
    tplCompetitive: "Competitive FPS Compact",
    tplFullSensor: "Full Sensor Debug",
    createdNotice: "Created overlay profile: {name}",
    duplicatedNotice: "Duplicated overlay profile: {name}",
    renamedNotice: "Renamed profile to {name}",
    deletedNotice: "Deleted profile and switched to {name}",
    lastProfileTip: "At least one profile is required",
  },
  th: {
    profile: "โปรไฟล์",
    newBtn: "สร้างใหม่",
    dupBtn: "ทำสำเนา",
    renameBtn: "เปลี่ยนชื่อ",
    deleteBtn: "ลบ",
    create: "สร้าง",
    save: "บันทึก",
    cancel: "ยกเลิก",
    namePlaceholder: "ชื่อโปรไฟล์ (เช่น Valorant)",
    templateLabel: "เทมเพลต",
    tplCurrent: "คัดลอกค่าปัจจุบัน",
    tplDefault: "ค่าเริ่มต้นมาตรฐาน",
    tplCompetitive: "Competitive FPS Compact",
    tplFullSensor: "Full Sensor Debug",
    createdNotice: "สร้างโปรไฟล์แล้ว: {name}",
    duplicatedNotice: "ทำสำเนาโปรไฟล์แล้ว: {name}",
    renamedNotice: "เปลี่ยนชื่อโปรไฟล์เป็น {name}",
    deletedNotice: "ลบโปรไฟล์และสลับไป {name} แล้ว",
    lastProfileTip: "ต้องมีอย่างน้อย 1 โปรไฟล์",
  },
} as const;

type FormMode = "none" | "create" | "rename";
type TemplateKey = "current" | "default" | "competitive" | "full-sensor";

export function OverlayProfilesBar({
  lang,
  currentConfig,
  busy,
  refreshKey,
  onProfileLoaded,
  onError,
  onNotice,
}: {
  lang: Lang;
  currentConfig: OverlayConfig;
  busy: boolean;
  refreshKey: number;
  onProfileLoaded: (config: OverlayConfig, profileName: string, switched: boolean) => void;
  onError: (msg: string | null) => void;
  onNotice: (msg: string | null) => void;
}) {
  const t = COPY[lang];
  const [profiles, setProfiles] = useState<OverlayProfile[]>([]);
  const [activeId, setActiveId] = useState<string>("");
  const [formMode, setFormMode] = useState<FormMode>("none");
  const [nameInput, setNameInput] = useState("");
  const [template, setTemplate] = useState<TemplateKey>("current");
  const [working, setWorking] = useState(false);

  useEffect(() => {
    let alive = true;
    invoke<OverlayProfilesPayload>("overlay_list_profiles")
      .then((res) => {
        if (!alive) return;
        setProfiles(res.profiles);
        setActiveId(res.active_profile_id);
        const active = res.profiles.find((p) => p.id === res.active_profile_id);
        if (res.config) {
          onProfileLoaded(res.config, active?.name || "Default", false);
        }
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, [refreshKey]); // eslint-disable-line react-hooks/exhaustive-deps

  const activeProfile = profiles.find((p) => p.id === activeId) ?? profiles[0] ?? null;
  const disabled = busy || working || profiles.length === 0;

  function applyPayload(
    res: OverlayProfilesPayload,
    switched: boolean,
    customNotice?: string
  ) {
    setProfiles(res.profiles);
    setActiveId(res.active_profile_id);
    const active = res.profiles.find((p) => p.id === res.active_profile_id);
    onProfileLoaded(res.config, active?.name || "Default", switched);
    if (customNotice) onNotice(customNotice);
  }

  async function handleSwitch(nextId: string) {
    if (!nextId || nextId === activeId || disabled) return;
    setWorking(true);
    onError(null);
    onNotice(null);
    try {
      const res = await invoke<OverlayProfilesPayload>("overlay_switch_profile", { id: nextId });
      applyPayload(res, true);
      setFormMode("none");
    } catch (err) {
      onError(typeof err === "string" ? err : String(err));
    } finally {
      setWorking(false);
    }
  }

  async function handleDuplicate() {
    if (!activeProfile || disabled) return;
    setWorking(true);
    onError(null);
    onNotice(null);
    try {
      const res = await invoke<OverlayProfilesPayload>("overlay_duplicate_profile", {
        id: activeProfile.id,
        newName: null,
      });
      const created = res.profiles.find((p) => p.id === res.active_profile_id);
      applyPayload(
        res,
        true,
        t.duplicatedNotice.replace("{name}", created?.name || activeProfile.name)
      );
      setFormMode("none");
    } catch (err) {
      onError(typeof err === "string" ? err : String(err));
    } finally {
      setWorking(false);
    }
  }

  async function handleDelete() {
    if (!activeProfile || profiles.length <= 1 || disabled) return;
    setWorking(true);
    onError(null);
    onNotice(null);
    try {
      const res = await invoke<OverlayProfilesPayload>("overlay_delete_profile", {
        id: activeProfile.id,
      });
      const nextActive = res.profiles.find((p) => p.id === res.active_profile_id);
      applyPayload(
        res,
        true,
        t.deletedNotice.replace("{name}", nextActive?.name || "Default")
      );
      setFormMode("none");
    } catch (err) {
      onError(typeof err === "string" ? err : String(err));
    } finally {
      setWorking(false);
    }
  }

  async function handleSubmitForm(e: React.FormEvent) {
    e.preventDefault();
    const trimmed = nameInput.trim();
    if (!trimmed || working) return;
    setWorking(true);
    onError(null);
    onNotice(null);
    try {
      if (formMode === "create") {
        const res = await invoke<OverlayProfilesPayload>("overlay_create_profile", {
          name: trimmed,
          template,
          baseConfig: template === "current" ? currentConfig : null,
        });
        const created = res.profiles.find((p) => p.id === res.active_profile_id);
        applyPayload(
          res,
          true,
          t.createdNotice.replace("{name}", created?.name || trimmed)
        );
      } else if (formMode === "rename" && activeProfile) {
        const res = await invoke<OverlayProfilesPayload>("overlay_rename_profile", {
          id: activeProfile.id,
          newName: trimmed,
        });
        const renamed = res.profiles.find((p) => p.id === activeProfile.id);
        applyPayload(
          res,
          false,
          t.renamedNotice.replace("{name}", renamed?.name || trimmed)
        );
      }
      setFormMode("none");
      setNameInput("");
    } catch (err) {
      onError(typeof err === "string" ? err : String(err));
    } finally {
      setWorking(false);
    }
  }

  if (profiles.length === 0) return null;

  return (
    <section className="rounded-[14px] border border-[var(--border)] bg-[var(--surface)] px-4 py-3">
      <div className="flex flex-wrap items-center justify-between gap-2.5">
        <div className="flex flex-wrap items-center gap-2.5">
          <span className="inline-flex items-center gap-1.5 text-xs font-semibold text-[var(--text2)]">
            <Layers className="h-3.5 w-3.5 text-[var(--accent-light)]" />
            {t.profile}
          </span>
          <select
            value={activeId}
            disabled={disabled}
            onChange={(e) => void handleSwitch(e.target.value)}
            aria-label={t.profile}
            className="h-8 min-w-[190px] rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text)] focus:border-[var(--accent-light)] focus:outline-none disabled:opacity-50"
          >
            {profiles.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        </div>

        <div className="flex flex-wrap items-center gap-1.5">
          <button
            type="button"
            disabled={disabled}
            onClick={() => {
              setFormMode((m) => (m === "create" ? "none" : "create"));
              setNameInput("");
              setTemplate("current");
            }}
            className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text)] transition hover:border-[var(--muted)] active:scale-[0.98] disabled:opacity-45"
          >
            <Plus className="h-3.5 w-3.5" />
            {t.newBtn}
          </button>
          <button
            type="button"
            disabled={disabled}
            onClick={() => void handleDuplicate()}
            className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98] disabled:opacity-45"
          >
            <Copy className="h-3.5 w-3.5" />
            {t.dupBtn}
          </button>
          <button
            type="button"
            disabled={disabled}
            onClick={() => {
              if (formMode === "rename") {
                setFormMode("none");
              } else {
                setFormMode("rename");
                setNameInput(activeProfile?.name || "");
              }
            }}
            className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--text2)] transition hover:border-[var(--muted)] hover:text-[var(--text)] active:scale-[0.98] disabled:opacity-45"
          >
            <Pencil className="h-3.5 w-3.5" />
            {t.renameBtn}
          </button>
          <button
            type="button"
            disabled={disabled || profiles.length <= 1}
            title={profiles.length <= 1 ? t.lastProfileTip : t.deleteBtn}
            onClick={() => void handleDelete()}
            className="inline-flex h-8 items-center gap-1.5 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs font-medium text-[var(--danger)] transition hover:border-[var(--accent-dim-border)] active:scale-[0.98] disabled:opacity-40"
          >
            <Trash2 className="h-3.5 w-3.5" />
            {t.deleteBtn}
          </button>
        </div>
      </div>

      {formMode !== "none" && (
        <form
          onSubmit={handleSubmitForm}
          className="x1t-enter mt-2.5 flex flex-wrap items-center gap-2 border-t border-[var(--border)] pt-2.5"
        >
          <input
            type="text"
            maxLength={48}
            value={nameInput}
            onChange={(e) => setNameInput(e.target.value)}
            placeholder={t.namePlaceholder}
            autoFocus
            className="h-8 min-w-[200px] flex-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text)] placeholder:text-[var(--muted)] focus:border-[var(--accent-light)] focus:outline-none"
          />
          {formMode === "create" && (
            <select
              value={template}
              onChange={(e) => setTemplate(e.target.value as TemplateKey)}
              aria-label={t.templateLabel}
              className="h-8 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] focus:border-[var(--accent-light)] focus:outline-none"
            >
              <option value="current">{t.tplCurrent}</option>
              <option value="default">{t.tplDefault}</option>
              <option value="competitive">{t.tplCompetitive}</option>
              <option value="full-sensor">{t.tplFullSensor}</option>
            </select>
          )}
          <button
            type="submit"
            disabled={working || !nameInput.trim()}
            className="inline-flex h-8 items-center gap-1 rounded-[8px] bg-[var(--accent)] px-3 text-xs font-semibold text-white transition hover:bg-[var(--accent-hover)] active:scale-[0.98] disabled:opacity-50"
          >
            <Check className="h-3.5 w-3.5" />
            {formMode === "create" ? t.create : t.save}
          </button>
          <button
            type="button"
            onClick={() => {
              setFormMode("none");
              setNameInput("");
            }}
            className="inline-flex h-8 items-center gap-1 rounded-[8px] border border-[var(--border)] bg-[var(--raised)] px-2.5 text-xs text-[var(--text2)] hover:border-[var(--muted)]"
          >
            <X className="h-3.5 w-3.5" />
            {t.cancel}
          </button>
        </form>
      )}
    </section>
  );
}

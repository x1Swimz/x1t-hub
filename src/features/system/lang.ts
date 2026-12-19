export function readStoredLang(): "th" | "en" {
  if (typeof window === "undefined") return "th";
  try {
    return window.localStorage.getItem("x1t-lang") === "en" ? "en" : "th";
  } catch {
    return "th";
  }
}

export function setLang(next: "th" | "en"): void {
  if (typeof document !== "undefined") {
    document.documentElement.lang = next;
  }
  if (typeof window !== "undefined") {
    try {
      window.localStorage.setItem("x1t-lang", next);
    } catch {}
    window.dispatchEvent(
      new CustomEvent<"th" | "en">("x1t:lang-change", { detail: next })
    );
  }
}

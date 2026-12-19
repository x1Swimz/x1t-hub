import type { Metadata } from "next";
import "@/features/downloader/downloader.css";
import "./globals.css";

export const metadata: Metadata = {
  title: "X1T Hub",
  description: "Universal Downloader, TikTok Checker, FPS Patcher Studio, and X1T Overlay",
  icons: { icon: "/icon.svg" },
};

const init = `(() => {
  try {
    const accents = ["prism", "crimson", "violet", "cyan", "emerald", "amber"];
    const appRaw = JSON.parse(localStorage.getItem("ud_appearance_v1") || "{}");
    let saved = localStorage.getItem("x1t-accent") || appRaw.accent;
    if (!localStorage.getItem("x1t-prism-theme-v1")) {
      if (saved === "crimson" && !appRaw.customAccent) {
        saved = "prism";
        appRaw.accent = "prism";
        localStorage.setItem("ud_appearance_v1", JSON.stringify(appRaw));
        localStorage.setItem("x1t-accent", "prism");
      }
      localStorage.setItem("x1t-prism-theme-v1", "1");
    }
    document.documentElement.dataset.accent = accents.includes(saved) ? saved : "prism";
    const theme = appRaw.theme === "light" || (appRaw.theme === "system" && window.matchMedia("(prefers-color-scheme: light)").matches) ? "light" : "dark";
    document.documentElement.dataset.theme = theme;
    document.documentElement.style.colorScheme = theme;
    const scales = ["100", "115", "125", "150"];
    document.documentElement.dataset.scale = scales.includes(appRaw.scale) ? appRaw.scale : "115";
    document.documentElement.dataset.density = appRaw.density === "compact" ? "compact" : "comfortable";
    document.documentElement.dataset.reduceEffects = String(appRaw.reduceEffects === true);
    const fonts = ["90", "100", "110", "125", "140", "150"];
    document.documentElement.dataset.font = fonts.includes(appRaw.fontScale) ? appRaw.fontScale : "110";
    const lang = localStorage.getItem("x1t-lang");
    document.documentElement.lang = lang === "en" ? "en" : "th";
  } catch {}
})();`;

export default function RootLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  return (
    <html lang="th" suppressHydrationWarning>
      <head>
        <link
          rel="preload"
          href="/fonts/InterVariable.woff2"
          as="font"
          type="font/woff2"
          crossOrigin="anonymous"
        />
        <script dangerouslySetInnerHTML={{ __html: init }} />
      </head>
      <body>{children}</body>
    </html>
  );
}

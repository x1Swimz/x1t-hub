import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HUB = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const ROOT = path.resolve(HUB, "..");
const SIDECARS = path.join(HUB, "sidecars");

function mustExist(p) {
  if (!fs.existsSync(p)) {
    throw new Error(`Missing required artifact: ${p}`);
  }
  return p;
}

function copyDir(src, dst) {
  mustExist(src);
  fs.rmSync(dst, { recursive: true, force: true });
  fs.cpSync(src, dst, { recursive: true });
}

function copyFile(src, dst) {
  mustExist(src);
  fs.mkdirSync(path.dirname(dst), { recursive: true });
  fs.copyFileSync(src, dst);
}

function gitHead(repoDir) {
  const gitDir = path.join(repoDir, ".git");
  const head = fs.readFileSync(path.join(gitDir, "HEAD"), "utf8").trim();
  if (!head.startsWith("ref: ")) return head.slice(0, 7);
  const ref = head.slice(5).trim();
  const refPath = path.join(gitDir, ref);
  if (fs.existsSync(refPath)) return fs.readFileSync(refPath, "utf8").trim().slice(0, 7);
  const packed = fs.readFileSync(path.join(gitDir, "packed-refs"), "utf8");
  const hit = packed.split(/\r?\n/).find((l) => !l.startsWith("#") && l.endsWith(` ${ref}`));
  return hit ? hit.slice(0, 7) : "unknown";
}

fs.rmSync(SIDECARS, { recursive: true, force: true });
fs.mkdirSync(SIDECARS, { recursive: true });

// 1. Shared FFmpeg binaries
const udBin = path.join(ROOT, "universal-downloader", "desktop", "bin");
for (const file of ["ffmpeg.exe", "ffprobe.exe", "ffmpeg-LICENSE.txt"]) {
  copyFile(path.join(udBin, file), path.join(SIDECARS, "bin", file));
}

// 2. X1T Overlay + PresentMon
const ovRoot = path.join(ROOT, "X1T Overlays");
copyFile(
  path.join(ovRoot, "target", "release", "x1t-overlay.exe"),
  path.join(SIDECARS, "overlay", "x1t-overlay.exe")
);
for (const file of ["presentmon.exe", "PRESENTMON-LICENSE.txt"]) {
  copyFile(path.join(ovRoot, "bin", file), path.join(SIDECARS, "overlay", "bin", file));
}

// 3. Provenance manifest
const versions = [
  `overlay\t1.2.2\t${gitHead(ovRoot)}`,
  `rust-core\t1.5.0\tin-process`,
].join("\n") + "\n";

fs.writeFileSync(path.join(SIDECARS, "VERSIONS.txt"), versions, "utf8");
console.log("Assembled sidecars:\n" + versions.trimEnd());

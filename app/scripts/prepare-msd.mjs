import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const profile = process.argv[2] ?? "debug";
if (profile !== "debug" && profile !== "release") {
  console.error(`unknown profile "${profile}" (expected debug or release)`);
  process.exit(1);
}

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "..", "..");

const cargoArgs = ["build", "-p", "msd"];
if (profile === "release") {
  cargoArgs.push("--release");
}
execFileSync("cargo", cargoArgs, { cwd: repoRoot, stdio: "inherit" });

const rustcInfo = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
const triple = rustcInfo
  .split("\n")
  .find((line) => line.startsWith("host:"))
  ?.slice("host:".length)
  .trim();
if (!triple) {
  console.error("could not read the host triple from rustc -vV");
  process.exit(1);
}

const ext = process.platform === "win32" ? ".exe" : "";
const source = join(repoRoot, "target", profile, `msd${ext}`);
const destDir = join(here, "..", "src-tauri", "binaries");
const dest = join(destDir, `msd-${triple}${ext}`);

mkdirSync(destDir, { recursive: true });
copyFileSync(source, dest);
console.log(`copied ${source} -> ${dest}`);

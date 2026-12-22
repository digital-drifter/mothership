// Every check CI runs, for this machine's platform: `npm run check`. The slow parts use separate
// target folders, so they run side by side.
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const app = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repo = resolve(app, "..");
const tauri = resolve(app, "src-tauri");

function run(command, cwd) {
  return new Promise((done) => {
    const child = spawn(command, { cwd, shell: true });
    let output = "";
    child.stdout.on("data", (data) => (output += data));
    child.stderr.on("data", (data) => (output += data));
    child.on("error", (error) => done({ ok: false, output: String(error) }));
    child.on("close", (code) => done({ ok: code === 0, output }));
  });
}

/** Runs a lane's steps in order and stops at the first failure. */
async function lane(name, cwd, commands) {
  for (const command of commands) {
    const started = Date.now();
    const { ok, output } = await run(command, cwd);
    console.log(`${ok ? "ok  " : "FAIL"} ${name}: ${command} (${((Date.now() - started) / 1000).toFixed(1)} s)`);
    if (!ok) {
      console.log(output);
      return false;
    }
  }
  return true;
}

const rust = ["cargo fmt --check", "cargo clippy --workspace --all-targets -- -D warnings", "cargo test --workspace"];
// The app's build needs the bundled msd to exist; building it here would wait on the daemon lane.
const sidecar = existsSync(resolve(tauri, "binaries")) ? [] : ["npm --prefix .. run prepare-msd -- debug"];

const results = await Promise.all([
  lane("frontend", app, ["npm run lint", "npm test", "npm run build"]),
  lane("daemon", repo, rust),
  lane("app", tauri, [...sidecar, ...rust]),
]);
process.exit(results.every(Boolean) ? 0 : 1);

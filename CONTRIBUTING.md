# Contributing

## Set up

- **Rust**: install `rustup`. The version in `rust-toolchain.toml` is picked up by itself.
- **Node 22**: see `.nvmrc`.
- The [system packages Tauri needs](https://v2.tauri.app/start/prerequisites/) for your platform.

```sh
cd app && npm ci
npm run app:dev      # the app, with its own daemon instance (app-dev) and settings
```

## Check your work

```sh
cd app && npm run check      # every check CI runs, side by side
```

Or one part at a time:

| Part | Where | Commands |
|---|---|---|
| Front end | `app/` | `npm run lint` (`lint:fix` to apply), `npm test`, `npm run build` |
| Daemon, CLI, core | the root | `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` |
| App backend | `app/src-tauri/` | the same three; it is a separate Cargo workspace |

What tests can't see is in [docs/app-check.md](docs/app-check.md). Run its steps for what you changed.

## Find your way

- `crates/msd-protocol`, `msd`, `msctl`: the session daemon, its protocol and its client.
- `crates/mothership-core`: projects, commands, notes and the sidebar model. No Tauri here.
- `app/src-tauri`: Tauri commands and the loop that sends the sidebar to the UI.
- `app/src`: plain TypeScript with signals (`state.ts`). `ipc.ts` lists every call to the backend.
- `docs/superpowers/specs`: why things are the way they are. Read the goals and non-goals first.

## When something goes wrong

- The app's log: `~/Library/Logs/app.mothership.desktop/` on macOS, `%LOCALAPPDATA%\app.mothership.desktop\logs\` on Windows. A dev build adds `.dev` to the folder name. `RUST_LOG=debug` logs more.
- The daemon's log: `~/Library/Application Support/Mothership/msd/<instance>/`, or `%LOCALAPPDATA%\Mothership\msd\<instance>\`.
- The sessions themselves: `msctl -L app ls`, or `-L app-dev` for a dev build.

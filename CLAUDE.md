# Mothership

A session daemon (`crates/`) and the Tauri app built on it (`app/`). Read [CONTRIBUTING.md](CONTRIBUTING.md) for the layout and commands, and `docs/superpowers/specs/` for design decisions.

- Run `cd app && npm run check` before calling a change done.
- There are two Cargo workspaces: the root and `app/src-tauri`. Check both.
- Every TypeScript function has an explicit return type. No UI or CSS framework.
- The sidebar must not touch the DOM when nothing changed; keep using `reconcileRows`.
- The daemon instance `app` belongs to the installed app and holds the user's live sessions. Never stop it or test against it; dev builds use `app-dev`.

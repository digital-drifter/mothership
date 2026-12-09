# Mothership Tauri app, v1 (sessions and terminals): design

## Intent

The Mothership is a desktop command center for a developer's projects. Each project has **agents**
(Claude Code, Codex, …), **commands** (dev servers, workers) and **terminals**. They run in sessions
that outlive the app, so quitting, crashing or rebuilding it loses nothing.

The current app is native macOS (Swift, in a separate repo, `the-mothership`) and runs sessions on
tmux. It is being rebuilt with **Tauri 2** so it also runs on **Windows**, on top of the `msd` session
daemon and the `msctl` client library in this repo (see `README.md` and
`2026-12-07-session-daemon-design.md`).

This document covers **v1**: everything needed to use the new app day to day instead of the Swift app
for sessions and terminals, on macOS and Windows.

## Goals

- Feature parity with the Swift app for projects, agents, commands and terminals (listed below).
- One code path on macOS and Windows. Linux should build but is not a v1 target.
- Sessions run in `msd`. The app is just one client: quitting it leaves everything running, and
  reopening it shows every screen exactly as it was.
- On first launch on a Mac, copy the Swift app's projects so nothing has to be set up again.

## Non-goals (later projects)

- **Tools** (Claude Code runs with saved instructions, schedules, results, permission rules,
  notifications, SSH connections).
- The **changes panel** (per-project git diff).
- Signing, notarization and auto-update. v1 ships unsigned, like the Swift app does today.
- Linux packaging.

## Anti-goals

- Losing a running session or its screen because the app quit, crashed or was updated.
- The sidebar redrawing every second when nothing changed (the Swift app has a test for this).
- Losing the Swift app's `tools` and `connections` settings on import: they are carried over untouched
  so the later Tools work finds them.
- Ever writing to the Swift app's files, or touching its tmux sessions.
- A home-made UI framework. The UI is plain TypeScript, and each hard piece leans on a well-known
  library (below).

## Constraints

- Tauri 2. The Rust backend uses the `msctl` client library (`Client` / `Incoming`) and the
  `msd-protocol` types. The webview cannot open a Unix socket or named pipe, so it never talks to
  `msd` directly.
- The UI is **plain TypeScript (no framework) built with Vite** (decided).
- `msd` ships inside the app. `msctl::daemon_start::default_msd_path()` looks for `msd` next to the
  running program (or `MSD_PATH`), and the app starts the daemon with `spawn_if_missing`.
- `msd` exits 30 s after its last session and client are gone. While the app is open it is a client,
  so the daemon stays up.
- The daemon detaches a client whose connection falls 4 MiB behind (the limit covers the whole
  connection, so the app attaches one session at a time), and the library detaches a session whose
  `Incoming` backlog passes 8 MiB. Either way the result is `Detached { Slow }`, and the terminal
  view must reattach (a reattach reseeds the screen).
- Repo rules: `cargo fmt`; no personal details in committed files or fixtures; commits end with the
  `Co-Authored-By` line.

## What v1 must do (inventory from the Swift app)

### Window
- A sidebar on the left and a detail area on the right. The detail area shows the selected session's
  terminal, or an empty state ("No projects yet", with an **Add Project…** button).

### Sidebar
- One section per project: its name, a fold/unfold arrow, and three groups: **Agents**, **Commands**,
  **Terminals**, each with a **+** button.
- Each row shows a status dot: not started, running (green) or exited with its code. **Agents** show a
  small spinner instead of the green dot while they are working: the session printed something in the
  last 3 seconds (`SessionInfo.last_activity`). Commands and terminals never spin.
- Drag a row up or down to reorder it within its group. The order is saved.
- **Commands** have a play/stop button on the row.
- Right-click a project: Rename…, Change Folder…, Remove… (it asks first, and warns that running
  sessions will be ended; it never touches the folder).
- Right-click a command: Start, Stop, Restart, Edit…, Delete… (asks first if it's running).
- Right-click an agent or terminal: Rename…, Restart, Close (asks first if it's running).
- **Add Project** button at the bottom of the sidebar.
- A project whose folder is missing shows that, and its sessions can't be started.

### Agents
- The **+** menu lists the enabled built-in agents plus **Custom…**. Picking one asks for a name,
  prefilled with the agent's name ("Claude Code"). Custom… asks for a name and a command.
- Built-in agents, by id, name and command: `claude` Claude Code `claude`; `codex` Codex `codex`;
  `gemini` Gemini CLI `gemini`; `antigravity` Antigravity `agy`; `copilot` GitHub Copilot `copilot`;
  `cursor` Cursor Agent `cursor-agent`; `aider` Aider `aider`; `opencode` OpenCode `opencode`;
  `amp` Amp `amp`. Only `claude` is enabled by default.

### Commands
- Saved in settings: a stable `slug` (made from the name when the command is added and never changed,
  so editing the name doesn't change its session), name, command, working directory (blank is the project folder, `~` is expanded,
  a relative path is relative to the project folder), and **Start automatically**.
- A new command is added stopped. When the app opens, it starts every command marked **Start
  automatically** that isn't already running.
- **Stop:** send an interrupt (Ctrl-C). If the same process is still running after **5 s**, kill it.
  A process that was started during the wait is left alone.
- **Restart:** respawn with the command as it is saved now. Edits take effect on the next Start or
  Restart.

### Terminals
- **+** opens the user's shell in the project folder, named "Terminal N" (the next unused number).

### Detail area
- The terminal for the selected row, attached live.
- An exited session shows "Exited (code N)" with **Start** or **Restart** (commands), or
  **Relaunch** and **Close** (agents and terminals). Its last screen stays visible.
- "Disconnected" with a **Reconnect** button when the connection to the daemon is lost.

### Settings
- A Settings window (⌘, / Ctrl+,) where you tick which built-in agents appear in the **+** menu.

### App menu and shortcuts
- ⌘O / Ctrl+O: Add Project. ⌘1…⌘9 / Ctrl+1…9: select the first item of the Nth project and unfold it.
- Quit (⌘Q, or closing the window on Windows) leaves every session running.
- **Stop All and Quit** (⌥⌘Q / Ctrl+Alt+Q) asks to confirm, ends every session, then quits. If that
  fails, the app stays open and shows the error.

### Errors
- A dismissible error banner for failed actions, as in the Swift app.

## Approaches considered

**How the UI reaches the daemon** (one sensible way):
- **Chosen:** the Rust backend holds the `msctl` `Client`. The UI calls Tauri commands for actions,
  and terminal bytes flow over binary Tauri channels.
- Rejected: a local WebSocket server between Rust and xterm.js. It adds a port and needs its own
  access check, for no gain.
- Rejected: the webview connecting to `msd` itself. Browsers can't open sockets or pipes.

**What the UI is written in:**
- React + TypeScript: the most ready-made parts and the best-supported by the implementing models,
  but more boilerplate.
- Svelte 5: less code, but fewer parts and less reliable output from the implementing models.
- **Plain TypeScript (chosen by the user)**, using framework-free libraries for the hard parts and
  well-known libraries' approaches where no such library exists.

**Importing the Swift app's projects:**
- **Copy once on first launch (chosen).** The apps stay independent afterwards.
- Rejected: sharing one settings file, because the two apps could overwrite each other.
- Rejected: no import.

**A forced Stop:**
- **Add `terminate` to `msd` (chosen):** keeps the last screen, like the Swift app.
- Rejected: using `kill`, which loses the screen of a command that ignored Ctrl-C.

**Shell on Windows:**
- **PowerShell (chosen):** `pwsh` if installed, otherwise Windows PowerShell.
- Rejected: PowerShell plus a shell setting (more to build and test for now).
- Rejected: cmd.exe (an awkward terminal, and quoting is fragile).

**App name while both apps exist on a Mac:**
- **"Mothership", with a new bundle identifier (chosen).** The user renames the Swift app's copy in
  `/Applications` (for example to `Mothership (tmux).app`) before installing.
- Rejected: a temporary name, which would mean renaming later and moving the settings folder.

## Design

### Repo layout
- A new workspace member `app/`: the Tauri project. `app/src-tauri/` is the Rust backend crate
  (`mothership-app`), and `app/src/` is the TypeScript UI built by Vite.
- The backend depends on `msctl` (library) and `msd-protocol` by path.
- `msd` is bundled with Tauri's `externalBin` (sidecar), so it sits next to the app's executable,
  which is where `default_msd_path()` looks.

### Identity and settings
- Product name **Mothership**, bundle identifier **`app.mothership.desktop`** (the Swift app is
  `local.mothership.app`).
- Settings live in `projects.json` in Tauri's app config folder
  (`~/Library/Application Support/app.mothership.desktop/` on macOS,
  `%APPDATA%\app.mothership.desktop\` on Windows).
- The format is the Swift app's `MothershipConfig`, version 1: `version`, `enabledAgents`, `projects`
  (`slug`, `name`, `path`, `commands`, `agentOrder`, `terminalOrder`, `tools`), `tools`,
  `connections`. `tools` and `connections` (app-wide and per project) are kept as raw JSON values,
  read and written back unchanged. Missing optional fields get the same defaults as the Swift app.
- Saves are atomic (write a temp file in the same folder, then rename).

### Import from the Swift app (macOS only)
- When the app's own `projects.json` doesn't exist and
  `~/Library/Application Support/Mothership/projects.json` does, copy it. Keep everything except
  `agentOrder` and `terminalOrder`, which name tmux sessions that don't exist in `msd`, so they
  start empty.
- **No autostart on the launch that imports** *(builder's call)*. The Swift app's copies of those
  commands may still be running in tmux, and starting them again would clash over ports. The banner
  says so: "Imported N projects from the Swift app. Commands set to start automatically will start
  next time."
- Only on first launch: once the app has its own file, it never reads the Swift app's file again.
- If the old file can't be parsed, start empty and show the error in the banner. The old file is
  never changed.

### Daemon connection
- `msd` keeps its socket and logs under `~/Library/Application Support/Mothership/msd/<instance>/`
  (its fixed `state_dir`). That's a subfolder `msd` owns, inside the Swift app's folder. It doesn't
  touch the Swift app's files, so it's left as is.
- The app uses its own daemon instance, **`app`** (so `msctl -L app ls` shows the app's sessions),
  separate from the `default` instance a developer uses with `msctl`.
- On startup the backend connects with `spawn_if_missing`, calls `subscribe`, then runs autostart.
- **Live state:** `SessionCreated`, `SessionChanged`, `SessionRemoved` and `Exited` events update a
  session table in the backend. On top of that, the backend polls `list` every **1 s** while the window
  is focused and every **5 s** otherwise, to pick up `last_activity` for the spinners. This is the Swift
  app's refresh policy.
- The backend sends the UI a **sidebar model**: projects, groups and rows, each row with id, display
  name, kind, state, exit code and busy. It sends a new model only when something in it changed.
  The UI updates only the rows whose values changed.
- **Lost connection** (the daemon died, or the pipe broke): every terminal shows "Disconnected" with
  **Reconnect**. Reconnect runs connect + subscribe again, and reattaches the selected session.

### Updating and developing while sessions run *(builder's call)*
- **`msd` runs from a copy.** On startup the backend copies the bundled `msd` to
  `<app data>/msd/<app version>/msd[.exe]`, if it isn't there yet, and starts the daemon from that path.
  The installer can then replace the app while the old `msd` keeps running, which matters on Windows,
  where a running exe can't be overwritten. Old copies whose version isn't running are deleted at
  startup.
- **An updated app keeps using the running daemon**, which holds the sessions. Protocol changes must stay
  backward compatible: new fields default, and unknown events and codes are skipped, as the protocol
  already allows. If connecting still fails with `VersionMismatch`, the app shows an error screen: your
  sessions are still running in an older daemon, so finish your work in them, then quit. The screen has
  a **Restart Daemon** button that asks for confirmation, ends the old daemon by its pid, along with its
  sessions, and reconnects. `msd` doesn't record its pid today. A small daemon change writes it to
  `msd.pid` in `state_dir` at startup, and that file is the only change to the old protocol's contract.
- **Debug builds are kept apart from daily use:** instance `app-dev`, bundle identifier
  `app.mothership.desktop.dev` (so a separate `projects.json`), and window title "Mothership (dev)".

### Session environment *(builder's call)*
- `CreateParams.env` holds overrides merged onto the daemon's environment. The app sends, on every
  `create` and `respawn`-by-recreate:
  - **macOS/Linux:** the app's own `PATH`, plus `LANG=en_US.UTF-8` when none of `LC_ALL`, `LC_CTYPE`
    or `LANG` is set to a UTF-8 locale (the Swift app's `TmuxLocale` rule). Programs still run under
    `$SHELL -lc`, as in the Swift app, so `.zprofile`/login files set the rest of PATH.
  - **Windows:** `Path`, read fresh from the registry (user Path appended to machine Path, with
    variables expanded). A tool installed after the app started is then found by the next new session.
- `respawn` keeps a session's original environment (the daemon reuses it). That matches tmux's
  `respawn-pane`, so a Restart doesn't pick up a newly installed tool. Close and start again does.

### Daemon changes
v1 needs two small changes in this repo's daemon crates, done before the app work that uses them:
- **`terminate` operation** (chosen by the user over losing the screen on a forced Stop). In
  `msd-protocol`: `Op::Terminate { name }`. In `msd`: end the session's whole process tree, the same way
  `kill` does (process group on Unix, Job object on Windows), but keep the session. Its emulator and
  screen stay, and it reports `Exited` and appears in `list` with `exit` set, exactly like a program that
  exited by itself. `respawn` works on it afterwards. Terminating an already-exited session is a no-op
  success. In `msctl`: `Client::terminate(name)` and an `msctl terminate <name>` command. Covered by the
  same kind of tests as `kill`, including "a grandchild is gone afterwards", on macOS, Windows and Linux.
  An older daemon replies with an unknown-op error. Then the app falls back to `kill`.
- **Pid file:** `msd` writes its pid to `msd.pid` in its `state_dir` at startup (see Updating).

### Sessions in `msd`
- Names: `ms-<projectSlug>-<kind>-<id>`, with kind `agent`, `cmd` or `term`. A command's id is its
  slug. An agent's or terminal's id is 6 random characters from `[a-z0-9]`. This is the Swift app's
  scheme.
- Labels: `project` (slug), `kind`, `name` (display name), `template` (the built-in agent's name, or
  empty). Rename sets the `name` label.
- **What runs:**
  - macOS/Linux: the user's login shell from the account record (falling back to `/bin/zsh`).
    `[shell, "-lc", run]` for agents and commands; `[shell, "-l"]` for terminals.
  - Windows: `pwsh.exe` found on PATH, else `powershell.exe`. Agents and commands run as
    `[ps, "-NoLogo", "-Command", run]`; terminals as `[ps, "-NoLogo"]`. The profile is loaded (no
    `-NoProfile`), the same way the login shell is on macOS.
- **Size:** sessions are created at the size of the terminal view if one is showing, otherwise
  200×50. Resizing the view sends `resize`.
- **Start command:** if the session exists and has exited, `respawn` it with the saved command and
  directory. If it doesn't exist, `create` it. If it is running, do nothing. Ignore a second Start
  while one is in flight.
- **Stop command:** `interrupt`. Wait 5 s, `list` again, and if the same pid is still running,
  `terminate` the session (see Daemon changes). It ends the process tree and keeps the session as exited, with its
  last screen, as the Swift app does. A second Stop while one is in flight is
  ignored.
- **Restart:** commands `respawn` with the command and directory as saved now. Agents and terminals
  `respawn` their original argv.
- **Close / Delete:** `kill`, then remove the row's saved place in the order.
- **Orphaned commands:** an exited `cmd` session that no longer matches a saved command is killed
  during refresh, as in the Swift app.
- **Sessions with no project:** sessions whose `project` label isn't a saved project appear in an
  "Other sessions" section, so they're never invisible. (The Swift app calls these orphan sections.)
- **Stop All:** kill every session, then quit. The app does not call `shutdown`: the daemon exits by
  itself 30 s later.

### Terminal view
- `@xterm/xterm` with `@xterm/addon-fit`, `@xterm/addon-webgl` (falling back to the default renderer if
  WebGL isn't available), `@xterm/addon-web-links` and `@xterm/addon-unicode11`. Scrollback is 10,000
  lines, matching the daemon.
- **Attach:** the UI asks the backend to attach a session at the view's size, and passes it a Tauri
  `Channel`. The backend calls `Client::attach` and forwards that session's `Output` bytes, seed first
  then live, to the channel as raw binary. Nothing is decoded or re-encoded. The seed is plain terminal
  output, so xterm.js only needs to `write` it into a freshly reset terminal.
- Each attach starts on a **reset terminal**, so a reattach after `Detached { Slow }` or Reconnect
  redraws the screen exactly once.
- **Input:** `onData` / `onBinary` → a Tauri command that calls `Client::input`.
- **Answers to terminal queries:** `msd` already answers programs' queries and strips them from client
  output, so xterm.js never sees them. Any replies xterm.js produces itself come from the user (mouse
  reports, focus events) and are forwarded as input. The Swift app's response gate is not needed.
- **Switching rows:** one terminal view. Selecting another row detaches the old session and attaches
  the new one. The daemon keeps everything, so attaching is cheap.
- **Fit:** refit on window or panel resize (debounced), and send `resize` with the new size.
- Default monospace font (SF Mono / Menlo on macOS, Cascadia Mono / Consolas on Windows), with no font
  setting in v1.

### UI building blocks
- **Drag to reorder:** SortableJS, one instance per group. On drop, the UI sends the group's new order
  to the backend, which saves it to `agentOrder`, `terminalOrder`, or the order of `commands`. Rows not
  listed in the saved order come after, oldest first.
- **Folding:** `<details>`/`<summary>` per project, with keyboard support following the WAI-ARIA
  APG tree view pattern. Which projects are folded is remembered in the UI's local storage.
- **Live status:** `@preact/signals-core`. Each row is bound to a signal holding that row's values,
  so only rows whose values changed redraw.
- **Menus:** Tauri native menus (`@tauri-apps/api/menu`): the app menu, and `Menu.popup()` for
  right-click menus and the **+** menus.
- **Dialogs:** confirmations and the folder picker use `@tauri-apps/plugin-dialog`. Forms (name,
  command, command editor) are HTML `<dialog>` elements.
- **Settings window:** a second Tauri window with the agent checkboxes.

### Packaging
- `tauri build` produces a `.app` (zipped, plus `.dmg`) for macOS Apple silicon, and an NSIS installer
  for Windows x86_64, each with `msd` inside. Builds are unsigned, and the README explains how to open
  an unsigned app on each platform.
- CI builds the app on macOS and Windows on every push. Building and uploading release artifacts
  happens on version tags.
- The window closing on Windows quits the app (sessions keep running). On macOS, closing the window
  leaves the app running, as usual for Mac apps.

## Testing

- Backend: unit tests for the config (round trip that preserves `tools`/`connections`, defaults for
  missing fields), import, session naming, label building, argv building per OS, ordering, the
  autostart planner and the stop sequence. Session logic runs against a real `msd` on a test instance.
  The helpers that start a test daemon (`TestDaemon`, `unique_instance`, `spawn_options`) are in
  `crates/msd/tests/common/mod.rs` and private to `msd`'s tests today. Move them behind `msd`'s
  existing `testing` feature so the app crate can use them.
- UI: unit tests (Vitest) for the sidebar model diffing and row updates.
- A manual check on macOS and Windows, written up like `docs/windows-check.md`. Import a Swift-app
  config (macOS). Start Claude Code, a dev server and a terminal. Quit and reopen the app and check the
  screens. Reorder, rename, Stop/Restart. Stop All and Quit, then check that nothing is left running.

## Reference

The Swift app's source (`the-mothership` repo, `Sources/MothershipCore`) is the reference for
behaviour this document describes as "as in the Swift app": `Config/Config.swift` (settings format and
defaults), `Config/AgentCatalog.swift`, `Tmux/SessionName.swift`, `Model/AppState.swift` (start, stop,
restart, rename, ordering, orphans) and `Model/RefreshPolicy.swift`.

## Left to the builder

- Module structure inside the backend and the UI.
- Styling, within "looks at home on macOS and Windows". Use system fonts and colours, and follow the
  OS light/dark setting.
- Exact debounce timings for refit and resize.
- Wording of messages not quoted above.

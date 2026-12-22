<div align="center">

# 🛸 Mothership

**Terminal sessions that outlive the app, on macOS and Windows.**

`msd` is a small session daemon that does tmux's job with a single code path on every platform.<br>
It runs agents, dev servers and shells on pseudo-terminals and keeps each one running and on screen,<br>
so the app can close, crash or be rebuilt and come back to exactly what was there.

[![CI](https://github.com/digital-drifter/mothership/actions/workflows/ci.yml/badge.svg)](https://github.com/digital-drifter/mothership/actions/workflows/ci.yml)
![Rust 1.100](https://img.shields.io/badge/rust-1.100-orange?logo=rust)
![Platforms](https://img.shields.io/badge/platforms-macOS%20·%20Windows%20·%20Linux-blue)
![Status](https://img.shields.io/badge/status-app%20v1%20·%20unsigned-yellow)

[Why](#why) · [How it works](#how-it-works) · [Quick start](#quick-start) · [msctl](#msctl) · [Client library](#client-library) · [The app](#the-app) · [Protocol](#protocol) · [Security](#security) · [Testing](#testing) · [Status](#status)

</div>

---

## Why

The Mothership started as a native macOS app that runs a project's agents (Claude Code, Codex, …), commands and terminals inside **tmux**. tmux keeps them alive when the app quits and lets the app reattach with their screens intact.

The app is being rebuilt with **Tauri 2** (a Rust backend with a TypeScript and xterm.js frontend) so it runs on Windows too. tmux doesn't exist on Windows; it only runs inside WSL, where agents would see Linux paths instead of your Windows projects. So the first piece is our own daemon:

| | tmux today | `msd` |
|---|---|---|
| Runs on | macOS, Linux | **macOS, Windows**, Linux |
| Pseudo-terminal | openpty | openpty · **ConPTY** |
| Reattach with the screen intact | ✅ | ✅ history, main and alternate screen, cursor, modes |
| Interface | command-line syntax | a typed protocol plus a Rust client library |
| Who can connect | your user | your user only (folder mode 0700 / owner-only pipe), checked on both sides |

## How it works

```mermaid
flowchart LR
    subgraph clients["Clients"]
        app["Tauri app"]
        cli["msctl<br/><sub>CLI</sub>"]
    end

    subgraph daemon["msd · one per user"]
        direction TB
        server["server<br/><sub>connections · requests · events</sub>"]
        s1["session actor<br/><sub>alacritty_terminal emulator</sub>"]
        s2["session actor<br/><sub>alacritty_terminal emulator</sub>"]
        server --- s1
        server --- s2
    end

    subgraph ptys["Programs"]
        p1["claude"]
        p2["npm run dev"]
    end

    app <-->|"Unix socket / named pipe"| server
    cli <-->|"Unix socket / named pipe"| server
    s1 <-->|"PTY"| p1
    s2 <-->|"PTY"| p2
```

- **One process per session, on its own PTY**: ConPTY on Windows, openpty on macOS and Linux. Killing a session kills its whole process tree, with a process group on Unix and a Job object on Windows.
- **An emulator in every session.** Each session feeds its output through an in-memory `alacritty_terminal` (10,000 lines of history), so the daemon always knows exactly what's on screen.
- **The seed.** When a client attaches, the daemon serializes that screen into bytes that redraw it exactly: history, the main screen, the alternate (full-screen) screen, colours, hyperlinks, cursor, scroll region and terminal modes. Live output follows straight after.
- **Started on demand, survives its clients.** The first `msctl` or app connection starts `msd` in the background, fully detached. It keeps running when the app or terminal that started it closes, and exits on its own 30 s after its last session and client are gone.
- **The daemon answers terminal queries itself.** Programs ask the terminal things like "where is the cursor?" or "what colour is the background?". The daemon answers those and strips the queries from client output, so a program never gets two answers, or none while no client is attached.

### Attaching, without a gap or a duplicate

Each attach is handled in a single step of the session's actor: reply, then seed, then subscribe. So the seed and the live stream line up byte for byte, with nothing lost and nothing repeated.

```mermaid
sequenceDiagram
    participant C as Client
    participant D as msd (session actor)
    participant P as Program (PTY)
    C->>D: attach "claude" (120×40)
    D-->>C: reply { session }
    D-->>C: seed (output frames, ≤ 1 MiB each)
    P->>D: new output
    D-->>C: live output
    C->>D: input frames (keystrokes)
    D->>P: write to PTY
```

If a client stops reading, its live queue is capped (4 MiB): it gets `detached { slow }` instead of slowing the daemon or its other sessions down, and can simply attach again.

## Quick start

```sh
# Build (the toolchain is pinned in rust-toolchain.toml)
cargo build --release -p msd -p msctl

# Start Claude Code in a session. The daemon starts by itself.
./target/release/msctl new claude -c ~/code/some-project -- claude

# Attach. Press Ctrl-] to detach and leave it running.
./target/release/msctl attach claude
```

Close the terminal, open a new one, attach again: the screen is exactly where you left it.

Prebuilt binaries for **Windows x86_64** and **macOS Apple silicon** are attached to each [release](https://github.com/digital-drifter/mothership/releases). On macOS, downloaded binaries lose their executable bit; run `chmod +x msd msctl` first.

## msctl

`msctl` drives every request the daemon understands. It's the test harness now and a debugging tool later.

| Command | What it does |
|---|---|
| `msctl new <name> [-c dir] [-x cols -y rows] [-l k=v]… -- <argv>…` | Start a session (default 200×50) |
| `msctl ls [--json]` | List sessions with state, pid, size and labels |
| `msctl attach <name>` | Interactive; **Ctrl-]** detaches (`--detach-key` to change) |
| `msctl send <name> "text\r"` | Type into a session (`\r \n \t \e \xNN`, or `--hex`, `--ctrl-c`) |
| `msctl capture <name> [--history]` | Print the screen (and scrollback) as plain text |
| `msctl resize <name> <cols> <rows>` | Resize; the latest resize from any client wins |
| `msctl label <name> k=v…` | Set labels; an empty value removes a key |
| `msctl respawn <name> [-c dir] [-- argv…]` | Restart the program and keep its history |
| `msctl kill <name>` | Kill the process tree and remove the session |
| `msctl terminate <name>` | End the process tree but keep the session and its screen |
| `msctl record <name> <file>` | Save the screen, then raw output, to a file until Ctrl-C |
| `msctl shutdown` | Stop the daemon and every session |

Add `-L <instance>` to any command to use a separate daemon (handy for testing: `-L scratch`).

```console
$ msctl ls
NAME    STATE      PID    SIZE    LABELS
claude  running    24446  120x40  kind=agent
dev     exited(0)  24502  200x50  kind=command
```

## Client library

The `msctl` crate's `client` module is what the Tauri backend builds on. It's built for a long-running app:

- **`Client` is `Clone + Send + Sync`.** Share it between tasks. One writer task owns the connection's write side.
- **Cancel-safe.** Drop any `request` or `input` future at any point, for example on a timeout or a cancelled command, and the connection stays intact.
- **Bounded.** Output waiting in `Incoming` is capped per session (8 MiB by default). If the app falls behind on one session, the library detaches that session and reports `Detached { reason: Slow }`, so replies and other sessions keep flowing.
- **Tolerates version differences.** Events and codes it doesn't recognise are skipped, never fatal, so a newer app can talk to an older daemon that's still holding your sessions.
- **Typed helpers** for every operation: `create`, `list`, `attach`, `detach`, `kill`, `terminate`, `respawn`, `resize`, `interrupt`, `set_labels`, `capture`, `subscribe`, `shutdown`.

```rust
use msctl::client::{Client, ConnectOptions, IncomingItem};
use msd_protocol::{CreateParams, Event};
use std::io::Write;

// Connect to the "default" daemon, starting it if it isn't running.
let (client, mut incoming) = Client::connect(
    "default",
    ConnectOptions { spawn_if_missing: true, ..Default::default() },
)
.await?;

client
    .create(CreateParams {
        name: "build".into(),
        cwd: ".".into(),
        argv: vec!["cargo".into(), "build".into()],
        env: Default::default(),
        cols: 120,
        rows: 40,
        labels: [("kind".into(), "command".into())].into(),
    })
    .await?;

// The seed (current screen + history) arrives first, then live output.
client.attach("build", Some((120, 40))).await?;

while let Some(item) = incoming.next().await {
    match item {
        IncomingItem::Output { data, .. } => std::io::stdout().write_all(&data)?,
        IncomingItem::Event(Event::Exited { code, .. }) => {
            println!("\n[exited {code:?}]");
            break;
        }
        _ => {}
    }
}
```

## Protocol

One protocol on every platform, over a local connection only your user can reach.

**Frames:** `u32 length (big-endian) | u8 type | payload`, at most 16 MiB.

| Type | Direction | Payload |
|---|---|---|
| `0` JSON | both | requests, replies and events |
| `1` output | daemon → client | `u32 name length · name · bytes` |
| `2` input | client → daemon | `u32 name length · name · bytes` |

**Requests** look like `{"id": 7, "op": "attach", "name": "claude", "cols": 120, "rows": 40}`. Replies echo the `id` with `"ok": true` or an `error` (`not_found`, `duplicate`, `invalid`, `spawn_failed`, `version_mismatch`, `internal`). Events have no `id`:

| Event | When |
|---|---|
| `exited { name, code }` | A session's program ended. Its last screen stays attachable. |
| `detached { name, reason }` | A client was detached, for example `slow` |
| `session_created` / `session_changed` / `session_removed` | Sent to subscribers, so a sidebar never has to poll |

The full protocol, including every operation and its fields, is in the [design](docs/superpowers/specs/2026-12-07-session-daemon-design.md#protocol).

## The app

The Mothership app is a desktop command center built on `msd`: Tauri 2, with a TypeScript and xterm.js front end. It's in `app/`, and runs on macOS and Windows.

**What v1 does**

- A rail with a tile per project, and a sidebar for the one you're in: its **Agents**, **Commands**, **Terminals** and **Notes**, with status dots, a working spinner on agents, drag to reorder and right-click menus. A red dot means a program failed.
- A blue dot on an agent, and on its project's tile, when it goes quiet after working while you were looking elsewhere: it is probably waiting for you.
- An action palette (**⌘K**, or **Ctrl+Shift+K** on Windows) to run, stop, create, rename and jump to anything, a **Processes** panel for the project's commands, and find in the terminal (**⌘F**, or **Ctrl+Shift+F**).
- Agents (Claude Code, Codex, Gemini CLI and more; tick which ones show in the **+** menu in Settings), commands with Stop (Ctrl-C, then kill after 5 s), Restart and **Start automatically**, and plain terminals. A project's folder being missing is shown, and its sessions can't be started.
- Every session runs in `msd`, so quitting the app leaves them all running and reopening it shows each screen as it was, even Claude Code's full-screen UI. **Stop All and Quit** ends them all first.
- It opens where you left it: the same window size, project and session.
- Notes: plain-text notes, as many as you like per project, in the sidebar next to its sessions. They save by themselves a moment after you stop typing, and again before the app closes or quits. Notes are saved when you quit from the menu or with Cmd+Q; a Dock quit or logout may lose text typed in the last half second.
- On macOS, the first launch imports the projects from the Swift app (see below).

**Build and develop**

```sh
cd app && npm ci && npm run app:build   # bundles are in app/src-tauri/target/release/bundle/
cd app && npm run app:dev               # a dev build, kept apart from the installed app
cd app && npm run check                 # every check CI runs, for the daemon and the app
```

You need Node 22 and Rust; see [CONTRIBUTING.md](CONTRIBUTING.md).

`app:build` makes a `.app` and a `.dmg` on macOS, and an NSIS `-setup.exe` on Windows. The dev build uses its own daemon instance and settings, so it never touches your daily one.

**Opening an unsigned build.** The builds aren't signed or notarized yet.

- macOS: open the app once, dismiss the warning, then go to **System Settings › Privacy & Security** and click **Open Anyway**.
- Windows: when SmartScreen says it protected your PC, click **More info**, then **Run anyway**.

**Coming from the Swift app.** Before installing, rename the Swift app to `Mothership (tmux).app`, because both are called Mothership. They're separate apps with separate settings, and they can run side by side. On first launch, the new app copies your projects from the Swift app's `projects.json` (except its tmux session order), shows a notice, and doesn't autostart anything that time. After that it never reads the Swift app's file again.

**Where settings live**

| | Path |
|---|---|
| macOS | `~/Library/Application Support/app.mothership.desktop/projects.json` |
| Windows | `%APPDATA%\app.mothership.desktop\projects.json` |
| Logs, macOS | `~/Library/Logs/app.mothership.desktop/` |
| Logs, Windows | `%LOCALAPPDATA%\app.mothership.desktop\logs\` |
| Notes, macOS | `~/Library/Application Support/app.mothership.desktop/notes/` |
| Notes, Windows | `%APPDATA%\app.mothership.desktop\notes\` |

If the file can't be read it's kept as `projects.json.broken-<time>` next to it, never deleted. Notes are private to the app: their text is only ever written under that notes folder, never into the project's folder.

**See the app's sessions from a terminal.** The app uses its own daemon instance, called `app`:

```sh
msctl -L app ls
```

A manual check to run on both platforms is in [docs/app-check.md](docs/app-check.md).

## Security

Only the current user can reach the daemon, and the client checks that it's talking to that user's daemon.

| | macOS / Linux | Windows |
|---|---|---|
| Endpoint | Unix socket in a private folder (mode 0700, owner checked, symlinks refused) | Named pipe with an owner-only DACL, remote clients rejected |
| Client check | Peer uid via `getpeereid` / `SO_PEERCRED` | Pipe server process's token SID |
| Single instance | `flock` lock file | `FILE_FLAG_FIRST_PIPE_INSTANCE` |

The daemon refuses to start if its folder has the wrong owner or permissions. `msctl record` creates its files readable only by you, since recordings can contain secrets.

## Testing

CI runs the daemon's tests on macOS, Windows and Linux, and the app's on macOS and Windows, with `fmt`, `clippy -D warnings` and Biome. `cd app && npm run check` runs the same checks locally.

- **Seed round trip:** feed bytes into emulator A, seed a fresh emulator B from A's seed, and require identical snapshots: every cell's character, colours, attributes, hyperlink and wrap flag, plus cursor, modes and title. Then feed both a short continuation and compare again, which catches state that only shows later, such as a pending wrap or the pen.
- **Property tests** (proptest): random streams of text, wide characters, emoji, SGR, cursor moves, scrolling, alternate screen and hyperlinks, at random sizes (20–120 × 5–50), cut at random points.
- **A corpus of real recordings:** Claude Code, `vim`, `less`, `top`, `ls` and a build log, all captured with `msctl record` and round-tripped.
- **Integration tests against a real daemon:** no gap or duplicate at the attach boundary (repeated at random moments), two clients at once, process-tree kill (grandchild check), access control, start on demand and idle exit, slow clients, cancel safety, and version tolerance.

```sh
cargo test --workspace
PROPTEST_CASES=5000 cargo test -p msd --test seed_roundtrip property   # dig deeper
```

## Status

The daemon began as the `v0.1.0` spike, to prove it can replace tmux on both platforms before the app was built on it:

| Check with a real Claude Code session | Windows 11 (conhost) | macOS (Terminal.app) |
|---|:---:|:---:|
| Start, ask questions, permission prompt | ✅ | ✅ |
| Detach, close the window, reattach: same screen | ✅ | ✅ |
| Resize while attached | ✅ | ✅ |
| Ctrl-Z keeps typing working | ✅ | n/a |
| Exit code shown, last screen still attachable | partly | ✅ |
| `kill` leaves no child processes | cmd ✅ · Claude Code pending | ✅ |

Windows' built-in ConPTY showed no problems, so shipping Windows Terminal's newer `conpty.dll` isn't needed. Details are in [docs/spike-results.md](docs/spike-results.md).

**The app (v1)** is built on this daemon. It covers projects, agents, commands and terminals on macOS and Windows; see [The app](#the-app). Its automated tests run in CI, and the manual check in [docs/app-check.md](docs/app-check.md) has not been run on a release build yet. Builds are unsigned.

## Repository layout

```
app/               the Tauri app: Rust backend (src-tauri) and TypeScript UI (src)
crates/
  msd-protocol/   message types, frame encoding, endpoints and access checks (no I/O runtime)
  msd/            the daemon: server, sessions, PTY spawn, emulator, query filter, seed serializer
    tests/        integration, round-trip, property and corpus tests
  msctl/          the CLI, and the client library the Tauri app reuses
docs/
  superpowers/specs/   the design
  superpowers/plans/   the implementation plan
  windows-check.md     the manual check for the daemon, step by step
  app-check.md         the manual check for the app
  spike-results.md     what the manual check found
```

## Further reading

- 📐 [Design](docs/superpowers/specs/2026-12-07-session-daemon-design.md): goals, anti-goals, protocol, the seed, and lifecycle
- 🪟 [Manual check](docs/windows-check.md): running a real Claude Code session through the daemon, on Windows and macOS
- 🖥️ [App manual check](docs/app-check.md): the app on macOS and Windows
- 📊 [Spike results](docs/spike-results.md)

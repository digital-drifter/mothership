# Session daemon (`msd`): design

Date: 2026-12-07
Status: draft (reviewed by a builder check), awaiting approval

## Intent

The Mothership (`~/Code/the-mothership`) is a native macOS app, written in Swift/SwiftUI, that runs a project's agents (Claude Code, Codex, …), commands (dev servers) and terminals in tmux sessions. tmux keeps those sessions running when the app quits or is rebuilt, and lets the app reconnect to them with their screens intact.

The app is being rebuilt as a cross-platform Tauri 2 app (Rust backend, TypeScript and xterm.js frontend) so it runs on Windows as well as macOS, and so it can be developed on either. tmux does not exist on Windows (only inside WSL, where agents would see Linux paths instead of the user's Windows projects), so the first piece is a small daemon of our own that does tmux's job on every platform with a single code path.

This document covers the daemon, its protocol, and a command-line client for testing. It ends with a manual check on a Windows PC: a real Claude Code session survives disconnecting and reconnecting with its screen intact. The Tauri app comes later and will be the daemon's main client.

## Goals

1. Run processes on pseudo-terminals that outlive the app: ConPTY on Windows, openpty on macOS.
2. Keep an in-memory terminal emulator (`alacritty_terminal`) for each session, so a client that connects later gets bytes that redraw the screen exactly: history, the main screen, the alternate (full-screen) screen, cursor and terminal modes.
3. Cover what the current app asks of tmux (see "Parity with tmux use" below).
4. Use one protocol on every platform over a local connection only reachable by the current user: a Unix domain socket on macOS and Linux, a named pipe on Windows.
5. Provide a CLI client (`msctl`) that can drive every request, including attaching interactively from a real terminal. It is the test harness now and a debugging tool later.
6. Run automated tests on macOS, Windows and Linux in CI.

## Non-goals

- The Tauri app, and porting `MothershipCore` (config, git diff, tools, scheduler). Those are later projects.
- Several panes or windows in one session. A session is one process on one PTY.
- tmux compatibility: no tmux command syntax and no reading tmux sessions.
- Network or remote access.
- Sessions surviving a daemon crash, a logout or a reboot (tmux doesn't offer this either).
- Resolving the user's login-shell environment (PATH from `.zshrc` and so on). That stays the app's job. The daemon runs exactly the command, folder and environment it is given.
- Linux as a supported target. It should work, and CI runs it because that's cheap, but no Linux-specific work is planned.

## Anti-goals (failures even if everything "works")

- Another user on the same machine can connect to the daemon, read a session's output, or type into it.
- Output is lost or duplicated at the moment a client attaches (the snapshot and the live stream must line up exactly).
- Killing a session leaves its child processes running, for example an agent's `node` processes still running in the background on Windows.
- The daemon dies when the app or the terminal that started it closes.
- A reconnected full-screen app (Claude Code) shows a garbled screen.

## Approaches considered

| | Approach | Trade-off |
|---|---|---|
| **A (chosen)** | Rust daemon, `alacritty_terminal` emulator for each session, our own screen-to-bytes serializer | Proven emulator (Alacritty, Zed, including Windows). We write about 300 lines of serializer, and that serializer is exactly what we can test exhaustively. One language with the Tauri app. |
| B | Rust daemon, `vt100` crate | Serializer built in, but the emulator is less proven with complex full-screen apps and reading history out is clumsy. |
| C | Node daemon, `@xterm/headless` and `@xterm/addon-serialize` (how VS Code restores terminals) | Serializer built in and matches xterm.js exactly, but we would ship a Node runtime and a native PTY module next to a Rust app: two languages, and much larger. |

Also rejected: tmux inside WSL (Linux paths, poor for Windows-native projects) and WezTerm's mux server (huge, and its protocol is internal).

The user chose A.

## Repository

A new repo at `~/Code/mothership` (sibling of `the-mothership`), a Cargo workspace:

```
mothership/
  Cargo.toml                # workspace
  crates/
    msd-protocol/           # message types, frame encoding/decoding, socket naming. No I/O runtime.
    msd/                    # the daemon (binary), plus a library part for tests
    msctl/                  # the CLI client (binary), plus a client library the Tauri app will reuse
  .github/workflows/ci.yml  # cargo fmt --check, clippy -D warnings, test on macos/windows/ubuntu
  docs/superpowers/{specs,plans}/
```

The `msctl` client library (connect, start the daemon if needed, send requests, receive events) is the code the Tauri backend will later depend on, so it lives in a library target, not inside `main.rs`.

The library's shape: `Client::connect(instance, ConnectOptions)` returns `(Client, Incoming)`. `Client` is cheap to clone and share between tasks; one writer task owns the connection's write side and takes fully encoded frames, so `request` and `input` can be dropped at any point without leaving a partial frame on the wire. `Incoming` is a separate receiver (`next()`) for output and events. Output waiting in `Incoming` is bounded per session (8 MiB by default, `ConnectOptions::max_incoming_bytes`): when an application falls behind on one session the library sends `detach` for it, drops its output until the next `attach`, and delivers a synthetic `Detached{reason: slow}`, so replies and the other sessions keep flowing. `Client` has typed helpers for every operation (`create`, `list`, `attach`, `detach`, `kill`, `terminate`, `respawn`, `resize`, `interrupt`, `set_labels`, `capture`, `subscribe`, `shutdown`) as well as a raw `request`. Events, detach reasons and error codes the library doesn't recognise are skipped (or read as `Unknown`), never fatal; likewise the daemon answers a request it can't parse with `invalid` and keeps the connection.

Runtime: `tokio`. Crates expected (the builder may substitute if there's a reason): `alacritty_terminal`, `portable-pty`, `interprocess` (tokio local sockets), `serde`/`serde_json`, `crossterm` (msctl raw mode), `clap`, `tracing`.

## Parity with tmux use

What the Swift app uses tmux for today (`Sources/MothershipCore/Tmux/` in `the-mothership`), and the daemon's equivalent:

| Today (tmux) | Daemon |
|---|---|
| `new-session -d -s NAME -c DIR -x 200 -y 50 CMD…` plus `@ms_project/@ms_kind/@ms_name/@ms_template` options | `create` with name, cwd, argv, env, size, labels (string map) |
| `list-panes -a -F …`: session name, pid, created, dead, dead status, the four labels, last activity | `list` returns all of these |
| `respawn-pane -k [-c DIR] [CMD]` | `respawn` (kills the running process tree first; optional new cwd/argv) |
| `send-keys C-c` | `write` of byte `0x03` (ConPTY turns it into Ctrl-C for the console app). Also offered as `interrupt` for convenience |
| `set-option @ms_name` | `set_labels` (merge; an empty string value removes the key) |
| `kill-session`, a missing session counts as killed | `kill`; `not_found` is a distinct error the client may ignore |
| `kill-server` | `shutdown` (kills every session, then exits) |
| `remain-on-exit on` | A session whose process exits stays listed with its exit code and its last screen, until `kill` or `respawn` |
| `history-limit 50000`, app seeds 10,000 lines | 10,000 lines of history for each session (a daemon-wide setting) |
| `window-size latest` | The most recent `resize` (from any client) wins |
| control mode `attach` + `capture-pane` snapshot (`SeedBuilder`) | `attach` returns a seed (bytes) and then streams output |
| `send-keys -H` (input) | binary input frame |
| socket name `-L mothership` | instance name (default `default`), so tests and demo instances never touch the real one |

## Daemon lifecycle

- **Starting:** a client that can't connect starts the daemon itself (`msd --instance NAME`), fully detached, then retries for up to 5 s.
  - On macOS and Linux: a new session (`setsid`), stdio to `/dev/null`, so the daemon survives the parent's terminal closing.
  - On Windows: `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`. If breakaway is refused (the parent's job forbids it), retry without it and log a warning.
- **Single instance:** the daemon takes the socket or pipe name. If it's already taken by a live daemon, the new one exits quietly. On Unix a leftover socket file with no listener is removed and taken.
- **Exiting:** when there are zero sessions and zero connected clients for 30 seconds, the daemon exits (like tmux exiting with no sessions), and also on `shutdown`. A daemon with sessions never exits by itself. Exited sessions count as sessions (as in tmux with `remain-on-exit`). Removing them is the app's job. Every open connection counts as a client, including one that only subscribes to events.
- **Version:** every connection starts with `hello` carrying the protocol version. On a mismatch the daemon replies with its own version and closes the connection, and the client reports it. Upgrading a running daemon is out of scope here. The app will need to handle "old daemon still holds sessions" later, as it would with tmux.
- **Logs:** `tracing` to a file in the instance's state folder, rotated daily, kept 7 days.

## Where things live

All per user, per instance:

| | macOS | Windows | Linux |
|---|---|---|---|
| State folder (logs) | `~/Library/Application Support/Mothership/msd/<instance>/` | `%LOCALAPPDATA%\Mothership\msd\<instance>\` | `$XDG_STATE_HOME/mothership/msd/<instance>/` |
| Socket / pipe | `$TMPDIR/msd-<uid>/<instance>.sock` (folder mode 0700; `$TMPDIR` keeps the path under the 104-byte limit) | `\\.\pipe\mothership-msd-<user SID>-<instance>` | `$XDG_RUNTIME_DIR/msd/<instance>.sock`, else `/tmp/msd-<uid>/…` (0700) |

Socket naming lives in `msd-protocol` so the daemon and every client agree on it.

## Access control (security requirement)

- Unix: the socket's folder is created 0700 and owned by the user. If it exists with other ownership or wider permissions, refuse to start and log why. Don't loosen or chown anything.
- Windows: create the named pipe with an explicit security descriptor that grants access only to the current user's SID (no Everyone, no Anonymous; the default pipe DACL gives Everyone read access, which is not acceptable). Reject remote clients (`PIPE_REJECT_REMOTE_CLIENTS`). If `interprocess` can't express this, create the pipe through `windows-sys` for the listener.
- An automated test on each platform checks the permissions or the DACL of a freshly started daemon.

## Sessions

A session has: `name` (unique, `[A-Za-z0-9._-]{1,128}`), `labels` (string to string), `cwd`, `argv`, `env` (overrides merged over the daemon's environment), `cols`/`rows`, `pid`, `created` (Unix seconds), `last_activity` (Unix seconds of the last output byte), and `exit` (null while running, else `{ code: i32 | null }`, where null means killed by a signal on Unix).

**Environment:** the daemon sets `TERM=xterm-256color` and `COLORTERM=truecolor` unless the request overrides them. The rest comes from the daemon's own environment with `env` merged over it. On Windows, names compare case-insensitively (`Path` and `PATH` are the same variable). Because the merge starts from the daemon's environment, `SystemRoot` and similar variables are always present. (The app is responsible for passing a complete environment, including `PATH`. See Non-goals.)

**Finding the program:** `argv[0]`, if it isn't a path, is searched on the `PATH` of the merged environment (the request's, not the daemon's own if they differ). On Windows the search also tries each `PATHEXT` extension, and a match ending in `.cmd` or `.bat` is run as `cmd.exe /d /s /c "<resolved path>" args…` with correct quoting. So `argv: ["claude"]` works whether Claude Code is installed as `claude.exe` or `claude.cmd`. A program that can't be found fails `create` with `spawn_failed` and a message naming the `PATH` that was searched.

**Session actor:** each session is owned by one tokio task that holds the emulator, the PTY writer, the attached subscribers and the metadata. A blocking reader thread reads the PTY and sends chunks to the actor. The actor feeds each chunk to the emulator, then forwards the same chunk to every subscriber. Because `attach` is handled inside the actor (serialize the emulator, reply with the seed, then add the subscriber), no chunk can fall between the seed and the stream, or appear in both. This is the guarantee behind the "no lost or duplicated output" anti-goal and must hold by construction, not by timing.

**Slow clients:** each subscriber has a bounded queue (for example 4 MiB of pending output). A subscriber that overflows is detached with a `detached{reason:"slow"}` event. It can attach again and get a fresh seed. The session itself never blocks on a client.

**Responses to the terminal:** the daemon is the terminal as far as programs are concerned, and it answers their queries itself: cursor position (`CSI 6n`, including ConPTY's own query at startup), device attributes (DA1/DA2), `DECRQM`, XTVERSION and colour queries (OSC 10/11/4). It writes the replies back to the PTY, so programs get answers even with no client attached. Colour queries are answered from a fixed default palette (dark background). A later `set_colors` request can let the app supply its theme, but that's out of scope here.

So that clients' terminals never answer as well (which would deliver a second reply to the program as typed input), the actor runs the output through a small stateful filter (`vte`-based, so sequences split across chunks are handled) that **removes those query sequences from what it forwards to clients**. The emulator still sees the unfiltered bytes. Clients therefore need no filtering of their own, and neither `msctl` nor the app's xterm.js has to know about this. OSC 52 (clipboard) and other non-query sequences pass through unchanged.

**Kitty keyboard protocol:** turned off in the emulator, so the daemon never advertises it. Programs then use the standard key encoding, which every client terminal (Windows Terminal, macOS Terminal, xterm.js) sends. If the daemon advertised it, programs would expect key encodings the client terminal doesn't produce.

**Process tree:** killing a session (`kill`, `respawn`, `shutdown`) ends the whole tree, not just the direct child.
- Unix: the child is a process group leader on the PTY. Send SIGHUP to the group, then SIGKILL after 2 s if anything remains.
- Windows: put the child in a Job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and terminate the job.
- An automated test spawns a shell that starts a grandchild, kills the session, and checks the grandchild is gone.

**Exit:** when the process exits, the actor records the exit code, keeps the emulator (the last screen stays attachable), and sends an `exited` event to subscribers and to clients subscribed to events.

**Daemon death:** sessions don't survive the daemon (see Non-goals). On Windows, `KILL_ON_JOB_CLOSE` means a daemon that crashes or is killed takes its sessions' process trees with it. That's intended: no orphans. On Unix, the PTY master closing sends SIGHUP to each session's group, with the same effect for well-behaved programs.

**Session rules:**
- `create` with a name that's already taken, whether the session is running or exited, fails with `duplicate`.
- `kill` ends the process tree and removes the session from the list. Clients attached to it get `detached{reason:"killed"}`, and subscribers get `session_removed`.
- `respawn` keeps the screen and history, so the old output stays visible above the new run (as tmux does). It resets terminal modes first (leaves the alternate screen; turns off mouse reporting, bracketed paste and application cursor keys), so a crashed full-screen program can't leave them on. It resets `exit`, `pid` and `created`.
- Attaching to an exited session returns the reply, then the seed, then an immediate `exited` event. No further output follows.
- Input (type-2 frames) is accepted from any connection, attached or not, just as `send-keys` works without attaching.
- `labels`: at most 64 keys, keys at most 128 bytes, values at most 4 KiB. `argv` and `env` are limited only by the frame size.
- `shutdown` is allowed from any connection. Only the user can connect at all (see Access control).

## The seed (screen serializer)

`msd::seed::serialize(&Term) -> Vec<u8>` returns bytes that, written to a fresh terminal of the same size, reproduce the emulator's state. In order:

1. Reset: `ESC c`-equivalent soft state (SGR 0, cursor home, clear screen and scrollback: `\e[0m\e[H\e[2J\e[3J`).
2. **History and the main screen:** every line of history, then the main screen's lines, with minimal SGR changes between cells: bold, dim, italic, underline (including curly, double, dotted and dashed if alacritty tracks them, and underline colour), blink, inverse, hidden, strikethrough; 16, 256 and truecolor foreground and background. Wide characters take two columns and the spacer cell is skipped. Lines that alacritty marks as wrapped are written without a line break, so the client's terminal reflows them on resize. OSC 8 hyperlinks are kept if alacritty tracks them. Trailing blank cells with default attributes are not written.
3. If the **alternate screen** is active: write the main screen's saved cursor, switch with `\e[?1049h`, and paint the alternate grid the same way.
4. **Cursor:** position, visibility (`?25`), shape if tracked.
5. **Modes:** application cursor keys (`?1`), application keypad, bracketed paste (`?2004`), mouse reporting (`?1000/1002/1003`) and encoding (`?1006`), focus reporting (`?1004`), auto-wrap, origin mode and scroll region if not default, and the window title (OSC 2).

**What "identical" means:** for automated tests, emulator state equality after a round trip (below), over everything `alacritty_terminal` tracks and the serializer writes. For the manual check, the screen after reconnecting looks the same as it did before detaching, and the same as running the program directly in Windows Terminal (or macOS Terminal). Anything `alacritty_terminal` doesn't track is a listed exclusion. We don't patch or fork alacritty for this spike. If an exclusion turns out to matter visibly for Claude Code, it becomes a follow-up. Synchronized output (`?2026`) is momentary rather than state, so it isn't serialized.

**Round-trip test (the main proof):** feed bytes B into emulator E1, serialize S, feed S into a fresh emulator E2 of the same size, then compare cell by cell (characters, attributes, colours, wrap flags) for history, the main screen and the alternate screen, plus cursor and modes. Run it over:
- hand-written cases for each item above
- a corpus of real recordings committed under `crates/msd/tests/corpus/`: a Claude Code session (working, a permission prompt, a diff view), `vim`, `top`, `less`, coloured `ls`/`git log`, and a long scrolling build log. Recordings are raw PTY output captured with `msctl record`. Hand-written synthetic cases come first. The macOS recordings are captured once `msctl record` works (Claude Code is installed and signed in on the development Mac). Windows recordings are added during the manual check.
- a property test with random byte streams drawn from a grammar of common sequences (text, SGR, cursor moves, erase, alt-screen switches, wraps).

Some state can't be sent through the byte stream (for example tab stops beyond defaults, or charsets). These are listed in the test as known exclusions, not silently skipped.

## Protocol

**Framing:** each frame is `u32 length (big-endian, includes the type byte) | u8 type | payload`. The maximum frame is 16 MiB.

| type | payload |
|---|---|
| `0` JSON | UTF-8 JSON message (below) |
| `1` output | `u32 session-name length | name | bytes` (daemon → client) |
| `2` input | `u32 session-name length | name | bytes` (client → daemon) |

**JSON messages:** requests are `{"id": u64, "op": "...", ...}`. Replies are `{"id": u64, "ok": true, ...}` or `{"id": u64, "ok": false, "error": {"code": "...", "message": "..."}}`. Events have no `id`: `{"event": "...", ...}`. Error codes: `not_found`, `duplicate`, `invalid`, `spawn_failed`, `version_mismatch`, `internal`.

| op | request fields | reply fields |
|---|---|---|
| `hello` | `protocol: 1`, `client: string` | `protocol`, `daemon_version`, `pid` |
| `create` | `name, cwd, argv: [string], env?: {k:v}, cols, rows, labels?: {k:v}` | `session` (as in `list`) |
| `list` | – | `sessions: [ {name, labels, cwd, argv, pid, created, last_activity, cols, rows, exit} ]` |
| `set_labels` | `name, labels` (merge; `""` removes) | `session` |
| `respawn` | `name, cwd?, argv?` | `session` |
| `interrupt` | `name` | – |
| `resize` | `name, cols, rows` | – |
| `kill` | `name` | – |
| `terminate` | `name` | – (ends the process tree like `kill` but keeps the session listed as exited, with its last screen and, if the program had already exited, its exit code; an older daemon answers `invalid` "unknown op") |
| `attach` | `name, cols?, rows?` (if given, the session is resized first, for every client, as "latest resize wins") | `session`; then the seed follows as output frames (see below) |
| `detach` | `name` | – |
| `capture` | `name, history?: bool` | `text` (plain UTF-8 lines, no escapes; for tests and tools) |
| `subscribe` | – | – (this connection now gets `session_*` events) |
| `shutdown` | – | – (connection closes once every session is killed) |

Events: `exited {name, code}`, `detached {name, reason}`, `session_created / session_changed / session_removed {session}` (for subscribers, so the app's sidebar doesn't poll). Output for attached sessions arrives as type-1 frames. One connection may attach to many sessions. Input arrives as type-2 frames, and input to a session that isn't running is dropped.

Ordering: the reply to `attach` is sent before any output frame for that session on that connection. The seed is sent as ordinary type-1 output frames straight after the reply (split into frames of at most 1 MiB), followed by live output. The client doesn't need to tell seed from live output: it writes everything to its terminal in order. The seed is not counted against the slow-client queue limit; only live output is. A full 10,000-line truecolor history can be a few MB, and base64 inside JSON would add a third to that, which is why the seed doesn't travel inside the JSON reply.

Sizes: the session has one size, the most recent `resize` or `attach` with a size, from any client. The seed is made at that size. A client whose terminal is a different size should send `resize` (`msctl attach` always does on attach). History reflow on resize is left to `alacritty_terminal`, which reflows wrapped lines; we trust it.

## `msctl` (CLI client)

```
msctl [-L <instance>] new <name> [-c <cwd>] [-x cols -y rows] [-l key=value]... -- <argv>...
msctl [-L <instance>] ls [--json]
msctl [-L <instance>] attach <name>        # raw mode; detach with Ctrl-] (configurable with --detach-key)
msctl [-L <instance>] send <name> <text>   # plus --hex, --ctrl-c
msctl [-L <instance>] capture <name> [--history]
msctl [-L <instance>] resize <name> <cols> <rows>
msctl [-L <instance>] label <name> key=value...
msctl [-L <instance>] respawn <name> [-c <cwd>] [-- <argv>...]
msctl [-L <instance>] kill <name>
msctl [-L <instance>] shutdown
msctl [-L <instance>] record <name> <file> # appends the session's raw output to a file (corpus capture)
```

`attach` sends `attach` with the local terminal's size, puts the local terminal in raw mode (crossterm), then writes everything it receives (seed, then live output) to it. It forwards keystrokes and sends a `resize` when the local window changes size (SIGWINCH on Unix, console events on Windows). It restores the terminal on detach, exit or panic. No input filtering is needed: the daemon strips queries from the stream (see Sessions). On Windows, `msctl` enables virtual-terminal input and output on its console.

`record` uses `attach` and writes every output frame to the file: the seed comes first (it redraws the current screen), then the raw PTY output from that moment on.

## Automated tests

On all three platforms in CI:
- protocol: frame encode/decode, every message round trip, a frame that's too large is rejected
- the seed round-trip suite (above)
- integration, against a daemon started with a unique instance name per test:
  - create, list, labels, interrupt, resize, kill, `not_found`, `duplicate`
  - an exited session keeps its exit code and screen; respawn restarts it
  - attach seed plus stream: the output of a process that prints a counter is neither missing nor duplicated across the seed/stream boundary, repeated 100 times with attach at random moments
  - two clients attached at once both get output, and the latest resize wins
  - the process tree is killed (grandchild check)
  - access control (socket folder mode / pipe DACL)
  - the daemon starts on demand and exits 30 s after its last session and client are gone (make the timeout configurable so the test is fast)
  - the daemon keeps running after the client process that started it exits

Test commands must exist on each OS: `sh -c` on Unix and `cmd /c` or `powershell -NoProfile -Command` on Windows, chosen in a small test helper.

## Build order (Windows risk first)

ConPTY is a terminal emulator in its own right. It re-renders the program's output, so the daemon's emulator sees ConPTY's rendering rather than the program's raw bytes. Older ConPTY versions also don't pass the alternate screen through, so a full-screen app's redraws can end up in history. Windows Terminal shows the same thing, because it also sits behind ConPTY, so this doesn't break the goal: we aim to match what Windows Terminal shows, not more. Because this is the biggest unknown, the build order proves it early:

1. Protocol, daemon with `create/list/attach/input/resize/kill`, a seed that writes only the visible screen and cursor, and `msctl attach`. Build it for Windows as soon as this works, and hand it to the user for an early run of steps 1–4 of the manual check.
2. The full serializer and the round-trip suite, then everything else.

Starting the daemon detached (no console of its own) and having it create ConPTY sessions is part of what step 1 confirms on real Windows.

**Fallback if ConPTY spoils the result:** use Microsoft's newer ConPTY (`conpty.dll` and `OpenConsole.exe` from the Windows Terminal release, MIT licensed, as VS Code and Windows Terminal do), shipped next to `msd`. `portable-pty` would need a small change or a local ConPTY wrapper to load it. Do this only if step 1 shows a visible problem the inbox ConPTY causes.

## Manual check on Windows (the spike's purpose)

The user runs this on their Windows PC (Windows 10 1809+ for ConPTY) with Claude Code installed and signed in, from a release build of `msd` and `msctl`:

1. `msctl new claude -c C:\path\to\a\project -- claude`.
2. `msctl attach claude`, then use Claude Code: ask it something, open a permission prompt, scroll.
3. Detach with Ctrl-], close the terminal window entirely, open a new one, then `msctl attach claude`: the screen is identical, Claude Code still responds, colours and the prompt box are intact.
4. Resize the window while attached: Claude Code redraws properly.
5. `msctl ls` shows the session. Exit Claude Code (`/exit`): `ls` shows the exit code, and attach still shows the last screen.
6. Start a new one, then `msctl kill claude`: Task Manager shows no `node`/`claude` processes left from it.
7. Repeat 1–4 on macOS.

Results go into a short notes file in the repo (`docs/spike-results.md`), with screenshots of any differences.

## What's left to the builder

- Exact crate versions, and module layout inside each crate.
- How `alacritty_terminal`'s event listener is wired into the actor (query replies, title changes).
- The SGR-minimizing algorithm in the serializer.
- Whether `interprocess` covers the Windows pipe security requirement or `windows-sys` is needed. Hand-rolling the Windows listener (a tokio named pipe server built from a raw handle, `tokio::net::windows::named_pipe::ServerOptions` plus a security descriptor) is an acceptable increase in scope. The DACL test reads the descriptor back with `GetSecurityInfo`. The user SID lookup (for the pipe name) lives in `msd-protocol`, Windows only.
- Rust version: the current stable at build time, pinned in `rust-toolchain.toml`.

## Decisions made by Claude (open to correction)

- The protocol is JSON with binary frames for terminal bytes, not a binary schema (protobuf). It's easy to debug, and the volume of control messages is small.
- 10,000 lines of history per session, and 30 s idle exit, matching today's seed size and tmux's behaviour.
- `Ctrl-]` to detach in `msctl`, since agents rarely use it.
- The daemon answers terminal queries itself, and clients must not.
- Linux runs in CI and must pass (it's cheap), but isn't a supported target.
- The daemon strips terminal queries from what it forwards to clients, so no client filters input.
- Kitty keyboard protocol off. Colour queries answered with a fixed dark palette for now.
- The seed is sent as output frames, not base64 inside JSON, and doesn't count against the slow-client limit.
- `respawn` keeps history and resets modes. Exited sessions keep the daemon alive until the app removes them.
- Pass criterion on Windows: match what Windows Terminal shows when running the program directly. Newer ConPTY from Windows Terminal only as a fallback.
- Build order: a thin end-to-end slice is tried on Windows before the serializer is finished.

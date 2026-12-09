# Spike results: session daemon on Windows

Date: 2026-12-08
Machine: Windows 11 Pro, build 10.0.26300 (x86_64)
Build: release build of `msd` and `msctl` from commit `5787160`, Rust 1.100.0 (MSVC)

## Automated checks

All run locally on the machine above, matching CI:

- `cargo fmt --check`: clean.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo test --workspace`: 157 passed, 0 failed, 1 ignored.
- The ignored timing test, `large_history_seeds_quickly` (release mode): a 10,000-line, 200-column seed of 2.1 MB serialized in about 20 ms.

## Manual check (Claude Code)

Steps from the design's "Manual check on Windows", run on a real Claude Code session (`msctl new claude -c <mothership repo> -- claude`).

| Step | Result |
|---|---|
| 1. Start Claude Code in a session | Pass |
| 2. Attach and use it (questions, a permission prompt, scrolling) | Pass |
| 3. Detach with Ctrl-], close the window, reattach from a new window | Pass: the screen was the same as before detaching, and Claude Code still responded |
| 4. Resize while attached | Pass: Claude Code redrew cleanly, and the session took the new size (109x56) |
| Ctrl-Z inside Claude Code (from `docs/windows-check.md`) | Pass: typing still worked |
| 5. `ls` and exit code | Partly seen: an earlier session that Claude Code exited listed as `exited(0)`. Attaching to an exited session was not tried |
| 6. `kill` leaves no `node`/`claude` processes | Not checked with `kill` on Claude Code. `shutdown` ended the Claude Code session's `claude.exe` and left no `msd` or `msctl` processes. The automated grandchild test passes on Windows, and a manual `kill` of a `cmd` session ended both `cmd.exe` and its `conhost.exe` |
| 7. Repeat on macOS | Not done |

The daemon log for the day had no warnings or errors.

## Differences from the plan

- Run in the classic Windows console (`conhost`), not Windows Terminal, which isn't installed on this machine. The pass criterion in the design is "matches what Windows Terminal shows", so steps 3 and 4 are worth repeating in Windows Terminal.
- The inbox ConPTY gave no visible problem, so the fallback (shipping Windows Terminal's newer `conpty.dll` and `OpenConsole.exe`) isn't needed yet.
- ConPTY fallback needed? No — the inbox ConPTY gave no visible problem, so the fallback isn't needed yet.

## macOS

Date: 2026-12-08
Machine: Apple silicon Mac, macOS 26
Build: the `msd-macos-aarch64` download from the `v0.1.0-spike` draft release (commit `40547fd`), run on a separate daemon instance (`-L spike`)
Claude Code: v2.1.339 (`claude --model haiku`), in Terminal.app

The check was driven by script: keys typed into a real Terminal.app window through AppleScript, plus `msctl send` and `msctl capture`. The screen was compared through Terminal's visible text, because screenshots weren't available. Colours and the cursor's exact position were not compared by eye.

| Step | Result |
|---|---|
| Download | The zip lost the executable bit, as the guide warns: `./msctl` gave "permission denied" until `chmod +x msd msctl` |
| 1. Start Claude Code in a session | Pass |
| 2. Use it (a question, a permission prompt) | Pass: it answered, and the Bash permission prompt drew correctly and accepted "1. Yes" |
| 3. Detach, close the window, reattach from a new window | Pass: the visible text after reattaching was identical to before detaching (prompt box and footer included), and Claude Code answered a message typed into the new window |
| 4. Resize while attached | Pass: attaching from an 80x24 window redrew at 80 columns; resizing the window to 120x40 redrew cleanly and the session took 120x40 |
| Ctrl-] detach | Pass: attach exited and the shell's terminal settings were restored (echo, line editing) |
| 5. `ls` and exit code, attach to an exited session | Pass: `exited(0)`; attaching showed the last screen and `[exited 0]`, then returned |
| 6. `kill` leaves no processes | Pass: Claude Code and the five processes it started (MCP servers via npm, node) were all gone after `kill` |

The daemon log had no warnings or errors. It recorded each session's create, exit and kill, and the daemon exited by itself after 30 seconds idle.

## Still open

- Steps 5 and 6 in full on Windows, on Claude Code (both pass on macOS).
- Steps 3 and 4 in Windows Terminal.
- Windows recordings for `crates/msd/tests/corpus/` (the design adds them during this check; none were captured).

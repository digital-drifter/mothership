# App check: the Mothership app on macOS and Windows

This checks that the Mothership app works end to end with the session daemon. It takes about 30 minutes per platform. Steps 1 to 7, 9, 11 and 12 apply to both platforms; steps 8 and 10 are Windows only.

## Before you start

You need Claude Code installed and signed in (`claude` works in a normal terminal), a project folder with a dev server you can start (for example `npm run dev`), and Node 22 and Rust if you build it yourself.

1. Get the app.
   - From a release: download `Mothership-macos-aarch64.zip` (and the `.dmg`) or the Windows `Mothership_*-setup.exe` from the GitHub release or the workflow run's artifacts.
   - Or build it: `cd app && npm ci && npm run app:build`. The bundles are in `app/src-tauri/target/release/bundle/`.
2. **macOS only:** if the Swift app is installed, rename it to `Mothership (tmux).app` first, then install the new `Mothership.app` into Applications.
3. The builds are unsigned. On macOS, open the app once, then **System Settings › Privacy & Security › Open Anyway**. On Windows, in SmartScreen click **More info**, then **Run anyway**.
4. The app's daemon is its own instance, `app`. To look at its sessions from a terminal, run `msctl -L app ls` (use the `msctl` from a release zip or `target/release/msctl`).
5. Settings are in `projects.json`: `~/Library/Application Support/app.mothership.desktop/` on macOS, `%APPDATA%\app.mothership.desktop\` on Windows.

## 1. Fresh install (macOS: with an import)

Start from nothing: quit the app, run `msctl -L app shutdown`, and move away the settings folder from "Before you start" if it exists.

- **macOS:** have the Swift app's `~/Library/Application Support/Mothership/projects.json` in place, with a few projects, and at least one command set to **Start automatically**. Open the app.
  - Expected: your Swift projects are in the sidebar, a banner says "Imported N projects from the Swift app. Commands set to start automatically will start next time.", and nothing started by itself (every dot is grey, `msctl -L app ls` shows no sessions).
  - Quit and open again. Expected: the banner is gone and the autostart commands now start.
- **Windows:** open the app. Expected: the empty state "No projects yet" with an **Add Project…** button. Add your project folder with it.

## 2. Start Claude Code, a dev server and a terminal

In one project:

1. Click **+** next to Agents, pick **Claude Code**, accept the name. Ask it something, and answer a permission prompt.
2. Add a command (for example `npm run dev`), then press its play button.
3. Click **+** next to Terminals and run a few commands.

Expected: each shows a green dot, its output looks right, and `msctl -L app ls` lists three sessions named `ms-<project>-agent-...`, `-cmd-...` and `-term-...`. Resize the window: all three redraw cleanly.

## 3. Quit and reopen

Quit the app (**Cmd+Q**, or close the window on Windows), then open it again.

Expected: all three sessions are still running (`msctl -L app ls` after quitting shows them), and when you reopen the app each screen is intact. Claude Code's full-screen UI is complete, with its prompt box, colours and cursor in place, and you can scroll up through earlier output. Type a message to Claude Code to confirm it still answers.

## 4. Reorder, rename, and Stop/Restart a command that ignores Ctrl-C

1. Drag a row up or down within its group, then quit and reopen. Expected: the order stays.
2. Right-click the terminal or agent, choose **Rename…**, and change the name. Expected: the new name shows and the session keeps running.
3. Add a command that ignores Ctrl-C, and start it:
   - macOS: `trap '' INT; echo started; while true; do sleep 1; done`
   - Windows (PowerShell): `[Console]::TreatControlCAsInput = $true; echo started; while ($true) { Start-Sleep 1 }`

   Press **Stop**. Expected: it shows a "Stopping" spinner for about 5 seconds, then is killed, and shows "Exited". Its last screen (`started`) stays visible.
4. Press **Restart** on it. Expected: it starts again with a clean process. Edit its command, press Restart again, and expected: the new command runs.

## 5. Folder missing

Rename or move a project's folder in Finder or File Explorer while the app is open (or before opening it).

Expected: the project shows that its folder is missing, and its sessions can't be started. Move the folder back (or use **Change Folder…** from the right-click menu) and expected: it works again.

## 6. Settings agent toggles

Open Settings (**Cmd+,** / **Ctrl+,**). Tick **Codex** and untick **Claude Code**.

Expected: the Agents **+** menu now lists Codex and Custom… but not Claude Code. Quit and reopen: the choice is kept. Put it back as it was.

## 7. Stop All and Quit

1. With sessions running, press **Opt+Cmd+Q** (macOS) or **Ctrl+Alt+Q** (Windows), and confirm.
2. Expected: the app quits.
3. Open **Activity Monitor** (macOS) or **Task Manager › Details** (Windows). Search for `msd`, `node`, `claude`.
   Expected: no `msd` child processes remain from the app's sessions (the daemon itself may still be there for up to 30 seconds, and then exits by itself), and no `claude` or dev server processes that this check started.
4. Open the app again. Expected: every session shows as not started.

## 8. Update over a running install (Windows only)

1. Install the first build (`...-setup.exe`) and start a few sessions, including Claude Code.
2. Build the second installer with a bumped version (change `version` in `app/src-tauri/tauri.conf.json`, for example to `1.0.1`), leave the app running (or quit it) and run that newer `...-setup.exe` over it. Check what the installer does: it should finish without asking you to close `msd`. Write down anything it asks or any file it says is in use.
3. Open the new app. Expected: the sessions are still running, the app reconnects to them, and each screen is intact.

Then repeat it with a second installer of the **same** version (rebuild without bumping, or reinstall the same file) while the app and its sessions are running. Expected: the install finishes, the app connects to the daemon that is already running, and the sessions are intact. The copy of `msd` that runs is kept as it is.

If the app instead shows an error screen saying your sessions are still running in an older daemon, note it. Do not press **Restart Daemon** until you have finished with those sessions, because it ends them.

## 9. The daemon dies while the app is open

1. With the app open and a session running, end the `msd` process (**Activity Monitor** on macOS, **Task Manager › Details** on Windows).
2. Expected: a "Disconnected" bar with a **Reconnect** button appears in the detail area, also when no row is selected, and it stays when you click another row (no attach is tried meanwhile).
3. Click **Reconnect**. Expected: the app connects (starting a new daemon), the bar goes, and the selected row, if any, attaches again. Sessions from before are gone, which is expected.

## 10. Ctrl+C in a terminal (Windows only)

Run a long command in a terminal (for example `ping -t localhost`) and press **Ctrl+C**. Expected: the command is interrupted.

Then select some output and press **Ctrl+C**. Expected: the text is copied, the selection goes, and nothing is interrupted. Press **Ctrl+V**. Expected: it is pasted at the prompt. **Ctrl+Shift+C** and **Ctrl+Shift+V** do the same.

## 11. Notes are saved when the app quits

1. Add a project if there is none, create a note in it, and type a line.
2. Quit straight away, within half a second of typing: **Cmd+Q** (macOS) or **File > Exit** (Windows). On Windows, repeat the check by closing the window instead.
3. Open the app again and select the note. Expected: the line is there.

## 12. Focus, find and window size

1. Click a running terminal in the sidebar and type at once. Expected: the text goes to the terminal. The same after **+** next to Terminals.
2. Press **Cmd+F** (macOS) or **Ctrl+Shift+F** (Windows) and search for something on screen. Expected: matches are highlighted and counted, Enter and Shift+Enter step through them, and Escape returns to the terminal.
3. Give an agent a task of more than a few seconds and switch to another project. Expected: when it finishes, its project's tile gets a blue dot, which goes when you select the agent.
4. Resize and move the window, quit and reopen. Expected: the same size and place, with the same session selected.

## What to send back

1. A pass or fail for each step 1 to 12, and what you saw if it failed.
2. Screenshots of any difference you noticed (steps 2 and 3 especially, before and after the quit).
3. The most recent `msd.YYYY-MM-DD.log` from `~/Library/Application Support/Mothership/msd/app/` (macOS) or `%LOCALAPPDATA%\Mothership\msd\app\` (Windows). It may contain project paths, so check it before sharing.
4. The output of `msctl -L app ls` after step 2.

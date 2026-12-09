# Windows check: Claude Code inside Mothership's session daemon

This checks that Claude Code looks right when it runs through the new session daemon on Windows. It takes about 20 minutes.

## What you need

- Windows 10 version 1809 or later (or Windows 11). To check, press the Windows key, type `winver`, and press Enter.
- Claude Code installed and signed in. Check by opening Windows Terminal, typing `claude`, and confirming it starts and answers.
- Windows Terminal (the default terminal on Windows 11; on Windows 10, install it from the Microsoft Store).
- Access to the GitHub repository `digital-drifter/mothership`, signed in to GitHub in your browser.

## Step 1: Get the Windows files

Option A (no tools needed): download the build from GitHub.

1. Open https://github.com/digital-drifter/mothership/actions/workflows/release.yml
2. Click the latest successful run (the one with a green tick). Runs start from a `v*` tag or from a manual run on `main`.
3. Scroll to the **Artifacts** section at the bottom of the run page and click **msd-windows-x86_64**. A zip file downloads.

Option B (only if Rust is installed): in a terminal inside the repository folder, run:

```powershell
cargo build --release
```

The two programs are then in `target\release\`.

## Step 2: Put both programs in one folder

1. Find the downloaded zip (usually in your Downloads folder) and right-click it, then choose **Extract All**.
2. Open the extracted folder. It should contain `msd.exe` and `msctl.exe`, and nothing else that matters.

   The programs are not code-signed, so Windows SmartScreen or Microsoft Defender may warn that they are unrecognised. If it does, click **More info**, then **Run anyway**. Or, once, in PowerShell inside that folder, run:

   ```powershell
   Unblock-File .\msd.exe, .\msctl.exe
   ```
3. Make a folder for the check if you like, for example `C:\mothership-check`, and copy both `.exe` files into it. (Both files must sit in the same folder.)
4. Open that folder in File Explorer, click the address bar, type `wt`, and press Enter. Windows Terminal opens in that folder.

Every command below is typed in that Windows Terminal window. A `.\` in front of a name means "the program in this folder".

## Step 3: The check

The check has seven steps. Sections 3.1 to 3.4 are steps 1 to 4, section 3.5 is an extra keyboard check, and sections 3.6 to 3.8 are steps 5 to 7.

### 3.1 Start Claude Code in a session

Replace `C:\path\to\a\project` with a real project folder on your PC, such as `C:\Users\you\code\some-project`.

```powershell
.\msctl.exe new claude -c C:\path\to\a\project -- claude
```

The first time you run any `msctl` command, it starts the daemon in the background by itself. Nothing else needs to be started.

### 3.2 Attach and use Claude Code

```powershell
.\msctl.exe attach claude
```

Claude Code appears in this window. Then:

- Ask it something simple, such as `what files are in this folder?`
- Ask it to do something that opens a permission prompt, such as `run the command dir`, and answer the prompt.
- Scroll up and down through the output with the mouse wheel or Shift + Page Up / Page Down.

### 3.3 Detach, close, and reattach

1. Press **Ctrl + ]** (Ctrl and the right square bracket). This detaches you and leaves Claude Code running. Your prompt comes back.
2. Press the **Up** and **Down** arrow keys at the prompt. They should work normally (show earlier commands, move through them). Tell us if they do not.
3. Close the Windows Terminal window completely.
4. Open a new Windows Terminal window in the same folder (click the address bar, type `wt`, press Enter).
5. Attach again:

```powershell
.\msctl.exe attach claude
```

Claude Code should appear exactly as it looked before you detached. Send it one more message to confirm it still responds.

### 3.4 Resize

While attached, drag the window edge to make it narrower and then wider. Claude Code should redraw cleanly, with no torn lines, leftover text, or a broken prompt box.

### 3.5 Ctrl-Z check

While Claude Code is attached, press **Ctrl + Z** once in the Claude Code prompt. Then type a short sentence and press Enter. Claude Code should still take the typing normally. Tell us if the keyboard stops responding or the screen freezes.

### 3.6 Exit code and the last screen

1. In Claude Code, type `/exit` and press Enter. Claude Code closes.
2. List the sessions:

```powershell
.\msctl.exe ls
```

The `claude` session is listed with its exit code, for example `exited(0)`.

3. Attach to it:

```powershell
.\msctl.exe attach claude
```

The last screen from Claude Code should still be shown. Press **Ctrl + ]** to leave.

### 3.7 Kill and check for leftover processes

1. Start Claude Code in a new session, as in 3.1:

```powershell
.\msctl.exe new claude -c C:\path\to\a\project -- claude
```

If `msctl` says a session called `claude` already exists, that is the exited session from 3.6. Remove it with `.\msctl.exe kill claude`, then run the command above again.

2. Kill the session:

```powershell
.\msctl.exe kill claude
```

3. Open Task Manager (press **Ctrl + Shift + Esc**), go to the **Details** tab, and look for `node.exe` and `claude.exe`. None started by this check should still be running. If other Claude Code windows you opened yourself are running, leave them alone and note that in your message.

### 3.8 Repeat on macOS

Repeat sections 3.1 to 3.4 on a Mac with Claude Code installed and signed in, using Terminal:

1. Download the `msd-macos-aarch64` artifact from the same GitHub Actions page (Apple silicon Macs only), or build with `cargo build --release -p msd -p msctl`. Put `msd` and `msctl` in one folder.
2. GitHub's download loses the programs' "run" permission, so in that folder run `chmod +x msd msctl`. Then run `xattr -d com.apple.quarantine msd msctl 2>/dev/null || true`. An error from the `xattr` line is harmless: it only means macOS had nothing to unblock.
3. Use `./msctl new claude -c /path/to/a/project -- claude`, then `./msctl attach claude`, and so on. Detach with **Ctrl + ]**. Close the Terminal window completely before reattaching from a new one.

Write the macOS results in the macOS section of `docs/spike-results.md`.

## Step 4: What to look for

Compare the screen before you detach with the screen after you reattach:

- **Prompt box:** its border is complete, with no missing or broken characters.
- **Colours:** text, the prompt box, and any highlighted items have the same colours as before.
- **Cursor position:** the cursor sits in the prompt box where you expect it, not at the top or bottom of the screen.
- **Scrollback:** after reattaching, you can scroll up and see earlier output.
- **Resize:** after resizing, Claude Code redraws properly.
- **Arrow keys:** they work normally in the terminal after detaching.
- **Ctrl-Z:** typing still works after pressing it inside Claude Code.

If something looks different, take a screenshot. Do not try to fix it.

## Step 5: Logs and stopping everything

The daemon writes a log file each day. To open the log folder in File Explorer, run:

```powershell
explorer $env:LOCALAPPDATA\Mothership\msd\default
```

The log files are named like `msd.2026-12-07.log`. The log may contain the project folder path, so check it before sharing it.

When you are finished, stop the daemon and all its sessions with:

```powershell
.\msctl.exe shutdown
```

## Step 6: What to send back

Send these to the person running this project:

1. A screenshot of Claude Code **before** you detached.
2. A screenshot of Claude Code **after** you reattached.
3. Any screenshot of a difference you noticed (resize, colours, prompt box).
4. The most recent `msd.YYYY-MM-DD.log` file from the log folder in step 5.
5. A one-line note: did the arrow keys work after detaching? Did Ctrl-Z break typing?
6. The output of `.\msctl.exe ls` after `/exit` (section 3.6), and whether Task Manager showed any `node.exe` or `claude.exe` left after `kill` (section 3.7).

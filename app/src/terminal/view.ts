import { effect } from "@preact/signals-core";
import { Channel, invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { type ITheme, Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";
import { confirmAction } from "../dialogs";
import { whenFontsReady } from "../fonts";
import { api, type Row } from "../ipc";
import { isMac, isWindows } from "../platform";
import { ownerOf, sectionOf } from "../project";
import { banner, connection, findOpen, sidebar } from "../state";
import { clipboardAction } from "./clipboard";
import { mountFind } from "./find";
import { decodeFrame, type Frame, type RawMessage } from "./frames";
import { DARK_THEME, LIGHT_THEME } from "./theme";

const RESIZE_DEBOUNCE_MS = 50;
const FONT_WAIT_MS = 1500;
const FALLBACK_FONT_FAMILY = 'ui-monospace, "SF Mono", Menlo, "Cascadia Mono", Consolas, "Liberation Mono", monospace';
const TERMINAL_FONT_FAMILY = `"JetBrains Mono", ${FALLBACK_FONT_FAMILY}`;
const MISMATCH_TEXT = "Your sessions are still running in an older daemon. Finish your work in them, then quit.";

export type Overlay =
  | { kind: "none" }
  | { kind: "mismatch" }
  | { kind: "disconnected" }
  | { kind: "exited"; code: number | null }
  | { kind: "notStarted" };

export interface OverlayInput {
  row: Row | null;
  /** The code of an exited frame seen on this attachment (null: exited without a code). */
  exitedCode: number | null | undefined;
  disconnected: boolean;
  mismatch: boolean;
}

/**
 * What to show over the terminal. Priority: mismatch, disconnected (also with no row, so there
 * is always a Reconnect), exited, not started.
 */
export function overlayFor(input: OverlayInput): Overlay {
  if (input.mismatch) return { kind: "mismatch" };
  if (input.disconnected) return { kind: "disconnected" };
  if (!input.row) return { kind: "none" };
  if (input.exitedCode !== undefined) return { kind: "exited", code: input.exitedCode };
  const state = input.row.state;
  if (state.state === "exited") return { kind: "exited", code: state.code };
  if (state.state === "notStarted") return { kind: "notStarted" };
  return { kind: "none" };
}

export interface TerminalView {
  /** Attaches the row (or just refreshes the bar when it is already attached). */
  show(row: Row): void;
  hide(): void;
  focus(): void;
  dispose(): void;
}

function themeFor(dark: boolean): ITheme {
  return dark ? DARK_THEME : LIGHT_THEME;
}

function button(label: string, onClick: () => void): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.textContent = label;
  b.addEventListener("click", onClick);
  return b;
}

function reportError(error: unknown): void {
  banner.value = { kind: "error", text: String(error) };
}

/**
 * Opens a hyperlink a program printed with OSC 8. Its text can hide where it really goes, so the
 * real address is confirmed first. xterm.js's own handler would call `window.open`, which does
 * nothing in the app's webview.
 */
async function openHyperlink(uri: string): Promise<void> {
  if (!/^https?:\/\//i.test(uri)) {
    throw new Error(`Only http and https links can be opened: ${uri}`);
  }
  if (await confirmAction("Open Link", uri, "Open")) await openUrl(uri);
}

export function mountTerminal(root: HTMLElement): TerminalView {
  const host = document.createElement("div");
  host.className = "term-host";
  const bar = document.createElement("div");
  bar.className = "term-bar";
  bar.hidden = true;
  const mismatch = document.createElement("div");
  mismatch.className = "term-mismatch";
  mismatch.hidden = true;
  const placeholder = document.createElement("div");
  placeholder.className = "term-placeholder";
  placeholder.hidden = true;
  root.classList.add("term-root");
  root.append(host, bar, placeholder, mismatch);

  const dark = window.matchMedia?.("(prefers-color-scheme: dark)");
  const term = new Terminal({
    scrollback: 10000,
    allowProposedApi: true,
    fontFamily: TERMINAL_FONT_FAMILY,
    fontSize: 13,
    theme: themeFor(dark?.matches ?? false),
    // For programs that pick their own colours without knowing the background.
    minimumContrastRatio: 4.5,
    linkHandler: {
      activate: (_event, uri) => {
        openHyperlink(uri).catch(reportError);
      },
    },
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  term.loadAddon(new Unicode11Addon());
  term.unicode.activeVersion = "11";
  term.loadAddon(
    new WebLinksAddon((_event, uri) => {
      openUrl(uri).catch(reportError);
    }),
  );
  term.open(host);
  try {
    const webgl = new WebglAddon();
    webgl.onContextLoss(() => webgl.dispose());
    term.loadAddon(webgl);
  } catch {
    // The default renderer stays.
  }
  const removeFind = mountFind(root, term, () => row !== null);
  const onThemeChange = (): void => {
    term.options.theme = themeFor(dark?.matches ?? false);
  };
  dark?.addEventListener?.("change", onThemeChange);

  let row: Row | null = null;
  let generation = 0;
  let channel: Channel<RawMessage> | null = null;
  let attachedId: string | null = null;
  let exitedCode: number | null | undefined;
  let disconnected = false;
  /** The connection to the daemon is down, whatever the attached terminal has seen. */
  let connectionDown = false;
  // Numbers attach and detach calls so the backend can drop one that arrives late. It starts
  // from the clock so a reloaded page never falls behind what the backend has already seen.
  let seq = Date.now();
  let lastSize: { cols: number; rows: number } | null = null;
  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  let versionMismatch = false;
  let disposed = false;

  function measure(): { cols: number; rows: number } {
    const proposed = fit.proposeDimensions();
    fit.fit();
    return proposed ?? { cols: term.cols, rows: term.rows };
  }

  /** A row whose project folder is missing can't be started. */
  function folderMissing(target: Row): boolean {
    const model = sidebar.peek();
    return (model && sectionOf(model, ownerOf(model, target.id))?.folderMissing) ?? false;
  }

  function renderOverlay(): void {
    const overlay = overlayFor({
      row,
      exitedCode,
      disconnected: disconnected || connectionDown,
      mismatch: versionMismatch,
    });
    mismatch.hidden = overlay.kind !== "mismatch";
    bar.replaceChildren();
    bar.hidden = overlay.kind === "none" || overlay.kind === "mismatch";
    placeholder.hidden = row !== null || overlay.kind === "disconnected";
    if (bar.hidden) return;
    const label = document.createElement("span");
    const buttons: HTMLButtonElement[] = [];
    if (overlay.kind === "disconnected") {
      label.textContent = "Disconnected";
      buttons.push(button("Reconnect", () => void reconnect()));
      bar.append(label, ...buttons);
      return;
    }
    if (!row) return;
    const current = row;
    const missing = folderMissing(current);
    const starting = (text: string, onClick: () => void): HTMLButtonElement => {
      const b = button(text, onClick);
      b.disabled = missing;
      if (missing) b.title = "The project's folder is missing";
      return b;
    };
    if (overlay.kind === "exited") {
      label.textContent = overlay.code === null ? "Exited" : `Exited (code ${overlay.code})`;
      if (current.kind === "command") {
        buttons.push(starting("Restart", () => run(api.restartSession(current.id))));
      } else {
        buttons.push(
          starting("Relaunch", () => run(api.restartSession(current.id))),
          button("Close", () => run(api.closeSession(current.id))),
        );
      }
    } else if (overlay.kind === "notStarted") {
      label.textContent = "Not started";
      buttons.push(starting("Start", () => run(startCommand(current))));
    }
    bar.append(label, ...buttons);
  }

  function run(action: Promise<unknown>): void {
    action.catch(reportError);
  }

  async function startCommand(target: Row): Promise<void> {
    const project = sidebar.value?.projects.find((p) => p.commands.some((c) => c.id === target.id));
    if (project && target.commandSlug) await api.startCommand(project.slug, target.commandSlug);
  }

  async function reconnect(): Promise<void> {
    const before = generation;
    try {
      await api.reconnect();
    } catch (error) {
      reportError(error);
      return;
    }
    // The connection event may already have reattached the row.
    if (generation === before) reattachSelected();
  }

  /** Attaches the selected row again after the daemon connection came back. */
  function reattachSelected(): void {
    if (!row) return;
    if (row.state.state === "notStarted") {
      detachCurrent();
      renderOverlay();
      return;
    }
    void attach(row);
  }

  /** Forgets the attached session and tells the backend to detach it. */
  function detachCurrent(): void {
    generation += 1;
    release();
    const had = attachedId !== null;
    attachedId = null;
    exitedCode = undefined;
    disconnected = false;
    term.reset();
    if (had) invoke("detach_terminal", { seq: ++seq }).catch(() => {});
  }

  function release(): void {
    if (channel) channel.onmessage = () => {};
    channel = null;
  }

  async function attach(target: Row): Promise<void> {
    const mine = ++generation;
    release();
    attachedId = target.id;
    exitedCode = undefined;
    disconnected = false;
    term.reset();
    const size = measure();
    lastSize = size;
    const next = new Channel<RawMessage>((message) => {
      if (mine !== generation) return;
      handleFrame(message);
    });
    channel = next;
    renderOverlay();
    try {
      await invoke("attach_terminal", {
        session: target.id,
        seq: ++seq,
        cols: size.cols,
        rows: size.rows,
        channel: next,
      });
    } catch (error) {
      if (mine !== generation) return;
      reportError(error);
    }
  }

  function handleFrame(message: RawMessage): void {
    let frame: Frame;
    try {
      frame = decodeFrame(message);
    } catch (error) {
      reportError(error);
      return;
    }
    switch (frame.kind) {
      case "output":
        term.write(frame.data);
        break;
      case "reset":
        term.reset();
        break;
      case "exited":
        exitedCode = frame.code;
        renderOverlay();
        break;
      case "disconnected":
        disconnected = true;
        renderOverlay();
        break;
    }
  }

  function sendInput(bytes: Uint8Array): void {
    if (!attachedId || disconnected || exitedCode !== undefined) return;
    invoke("terminal_input", bytes, {
      headers: { session: encodeURIComponent(attachedId) },
    }).catch(() => {});
  }

  term.onData((data) => sendInput(new TextEncoder().encode(data)));
  // Enter and Shift+Enter are both "\r" in the standard key encoding, so a program can't tell
  // them apart. Send Shift+Enter as ESC CR (the Alt+Enter encoding), which agent CLIs read as
  // "insert a newline".
  const platform = { mac: isMac(navigator.userAgent), windows: isWindows(navigator.userAgent) };
  term.attachCustomKeyEventHandler((event: KeyboardEvent): boolean => {
    const clipboard = clipboardAction(event, platform, term.hasSelection());
    // Not handled here means the webview pastes, which xterm.js passes on to the program.
    if (clipboard === "paste") return false;
    if (clipboard === "copy") {
      event.preventDefault();
      if (term.hasSelection()) {
        navigator.clipboard.writeText(term.getSelection()).then(() => term.clearSelection(), reportError);
      }
      return false;
    }
    const shiftEnter = event.key === "Enter" && event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey;
    if (!shiftEnter) return true;
    if (event.type === "keydown") sendInput(new Uint8Array([0x1b, 0x0d]));
    return false;
  });
  term.onBinary((data) => sendInput(Uint8Array.from(data, (c) => c.charCodeAt(0) & 0xff)));

  /** Re-measures the host and tells the backend when the size changed. */
  function syncSize(): void {
    if (!attachedId) {
      // Nothing attached: keep the size new sessions will start with up to date.
      const proposed = fit.proposeDimensions();
      if (proposed) invoke("set_view_size", { ...proposed }).catch(() => {});
      return;
    }
    const size = measure();
    if (lastSize && size.cols === lastSize.cols && size.rows === lastSize.rows) return;
    lastSize = size;
    invoke("resize_terminal", { session: attachedId, ...size }).catch(() => {});
  }

  const observer = new ResizeObserver(() => {
    clearTimeout(resizeTimer);
    resizeTimer = setTimeout(syncSize, RESIZE_DEBOUNCE_MS);
  });
  observer.observe(host);
  // Cell sizes change once the web font arrives, so fit again then.
  const remeasure = (): void => {
    if (disposed) return;
    // xterm caches the cell size it measured with the fallback font; two real option changes
    // make it measure again with the web font.
    term.options.fontFamily = FALLBACK_FONT_FAMILY;
    term.options.fontFamily = TERMINAL_FONT_FAMILY;
    term.clearTextureAtlas?.();
    syncSize();
  };
  // A font that arrives after the wait timed out gets one more re-measure.
  void whenFontsReady(document.fonts, FONT_WAIT_MS, remeasure).then(remeasure);

  mismatch.append(
    Object.assign(document.createElement("p"), { textContent: MISMATCH_TEXT }),
    button("Restart Daemon", () => {
      run(
        (async () => {
          const ok = await confirmAction(
            "Restart Daemon",
            "Restarting the daemon ends every running session.",
            "Restart Daemon",
          );
          if (ok) await api.restartDaemon();
        })(),
      );
    }),
  );
  const stopWatching = effect(() => {
    const state = connection.value.state;
    versionMismatch = state === "versionMismatch";
    const wasDown = connectionDown;
    connectionDown = state === "disconnected";
    renderOverlay();
    if (wasDown && state === "connected") reattachSelected();
  });

  return {
    show(next: Row): void {
      const previous = row;
      if (previous?.id !== next.id) findOpen.value = false;
      row = next;
      if (connectionDown) {
        // Nothing can attach until Reconnect succeeds; it reattaches this row.
        renderOverlay();
        return;
      }
      if (next.state.state === "notStarted") {
        // There is no session to attach until it starts.
        detachCurrent();
        renderOverlay();
        return;
      }
      const wasRunning = previous?.state.state === "running";
      const isRunning = next.state.state === "running";
      const sameSession = attachedId === next.id;
      // A new row, or the same row coming back to life, gets a fresh attach.
      if (!sameSession || (!wasRunning && isRunning)) {
        void attach(next);
      } else {
        renderOverlay();
      }
    },
    hide(): void {
      row = null;
      findOpen.value = false;
      detachCurrent();
      renderOverlay();
    },
    focus(): void {
      term.focus();
    },
    dispose(): void {
      disposed = true;
      stopWatching();
      removeFind();
      observer.disconnect();
      clearTimeout(resizeTimer);
      dark?.removeEventListener?.("change", onThemeChange);
      detachCurrent();
      term.dispose();
      root.replaceChildren();
      root.classList.remove("term-root");
    },
  };
}

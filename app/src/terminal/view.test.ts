import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Row } from "../ipc";

const mocks = vi.hoisted(() => {
  class FakeChannel {
    static instances: FakeChannel[] = [];
    onmessage: (message: unknown) => void;
    constructor(onmessage?: (message: unknown) => void) {
      this.onmessage = onmessage ?? (() => {});
      FakeChannel.instances.push(this);
    }
  }
  class FakeTerminal {
    static instances: FakeTerminal[] = [];
    cols = 80;
    rows = 24;
    options: Record<string, unknown>;
    unicode = { activeVersion: "" };
    written: Uint8Array[] = [];
    resets = 0;
    dataHandler: (d: string) => void = () => {};
    binaryHandler: (d: string) => void = () => {};
    constructor(options: Record<string, unknown>) {
      this.options = options;
      FakeTerminal.instances.push(this);
    }
    loadAddon = vi.fn();
    open = vi.fn();
    focus = vi.fn();
    dispose = vi.fn();
    write(data: Uint8Array): void {
      this.written.push(data);
    }
    reset(): void {
      this.resets += 1;
    }
    onData(handler: (d: string) => void): void {
      this.dataHandler = handler;
    }
    onBinary(handler: (d: string) => void): void {
      this.binaryHandler = handler;
    }
    hasSelection = (): boolean => false;
    keyHandler: (e: KeyboardEvent) => boolean = () => true;
    attachCustomKeyEventHandler(handler: (e: KeyboardEvent) => boolean): void {
      this.keyHandler = handler;
    }
  }
  return {
    invoke: vi.fn(async (_cmd: string, _args?: unknown, _opts?: unknown): Promise<unknown> => undefined),
    FakeChannel,
    FakeTerminal,
    fitSize: { cols: 80, rows: 24 },
    fitCalls: { propose: 0, fit: 0 },
    confirmAction: vi.fn(async () => true),
    openUrl: vi.fn(async (_url: string): Promise<void> => undefined),
    fontsReady: vi.fn(async (_fonts?: unknown, _ms?: number, _onLate?: () => void): Promise<void> => undefined),
  };
});

vi.mock("@tauri-apps/api/core", () => ({ invoke: mocks.invoke, Channel: mocks.FakeChannel }));
vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: mocks.openUrl }));
vi.mock("@xterm/xterm", () => ({ Terminal: mocks.FakeTerminal }));
vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit(): void {
      mocks.fitCalls.fit += 1;
    }
    proposeDimensions(): { cols: number; rows: number } {
      mocks.fitCalls.propose += 1;
      return { ...mocks.fitSize };
    }
  },
}));
vi.mock("./find", () => ({ mountFind: () => () => undefined }));
vi.mock("@xterm/addon-unicode11", () => ({ Unicode11Addon: class {} }));
vi.mock("@xterm/addon-web-links", () => ({ WebLinksAddon: class {} }));
vi.mock("@xterm/addon-webgl", () => ({
  WebglAddon: class {
    onContextLoss(): void {}
    dispose(): void {}
  },
}));
vi.mock("../dialogs", () => ({ confirmAction: mocks.confirmAction }));
vi.mock("../fonts", () => ({ whenFontsReady: mocks.fontsReady }));

import { banner, connection, sidebar } from "../state";
import { decodeFrame } from "./frames";
import { mountTerminal, overlayFor, type TerminalView } from "./view";

const agent: Row = {
  id: "proj-claude",
  kind: "agent",
  name: "claude",
  state: { state: "running" },
  busy: false,
  commandSlug: null,
};
const command: Row = {
  id: "proj-cmd",
  kind: "command",
  name: "dev",
  state: { state: "running" },
  busy: false,
  commandSlug: "dev",
};

function send(channel: InstanceType<typeof mocks.FakeChannel>, ...bytes: number[]): void {
  channel.onmessage(new Uint8Array(bytes).buffer);
}

function calls(cmd: string): unknown[][] {
  return mocks.invoke.mock.calls.filter((c) => c[0] === cmd).map((c) => c.slice(1));
}

const flush = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

let root: HTMLElement;
let mounted: TerminalView[] = [];

/** Mounts a view that is disposed after the test: views watch the shared connection signal. */
function mount(): TerminalView {
  const view = mountTerminal(root);
  mounted.push(view);
  return view;
}

afterEach(() => {
  vi.useRealTimers();
  for (const view of mounted) view.dispose();
  mounted = [];
});

beforeEach(() => {
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe(): void {}
      disconnect(): void {}
    },
  );
  mocks.invoke.mockClear();
  mocks.confirmAction.mockClear();
  mocks.confirmAction.mockResolvedValue(true);
  mocks.openUrl.mockClear();
  banner.value = null;
  mocks.fontsReady.mockReset();
  mocks.fontsReady.mockResolvedValue(undefined);
  mocks.FakeChannel.instances.length = 0;
  mocks.FakeTerminal.instances.length = 0;
  mocks.fitCalls.propose = 0;
  mocks.fitCalls.fit = 0;
  mocks.fitSize.cols = 80;
  mocks.fitSize.rows = 24;
  connection.value = { state: "connected", message: "" };
  document.body.replaceChildren();
  root = document.createElement("div");
  document.body.append(root);
});

describe("overlayFor", () => {
  const base = { row: agent, exitedCode: undefined, disconnected: false, mismatch: false };
  it("is none for a running row", () => {
    expect(overlayFor(base)).toEqual({ kind: "none" });
  });
  it("is disconnected even with no row", () => {
    expect(overlayFor({ ...base, row: null, disconnected: true })).toEqual({
      kind: "disconnected",
    });
    expect(overlayFor({ ...base, row: null }).kind).toBe("none");
  });
  it("prefers mismatch, then disconnected, then exited", () => {
    const all = { ...base, exitedCode: 1, disconnected: true, mismatch: true };
    expect(overlayFor(all).kind).toBe("mismatch");
    expect(overlayFor({ ...all, mismatch: false }).kind).toBe("disconnected");
    expect(overlayFor({ ...all, mismatch: false, disconnected: false })).toEqual({
      kind: "exited",
      code: 1,
    });
  });
  it("derives exited from the row state, with a null code", () => {
    const exited = { ...agent, state: { state: "exited", code: null } } as Row;
    expect(overlayFor({ ...base, row: exited })).toEqual({ kind: "exited", code: null });
  });
  it("is notStarted for a command that never ran", () => {
    const idle = { ...command, state: { state: "notStarted" } } as Row;
    expect(overlayFor({ ...base, row: idle }).kind).toBe("notStarted");
  });
});

describe("terminal view", () => {
  it("creates the terminal with the required options", () => {
    mount();
    const term = mocks.FakeTerminal.instances[0];
    expect(term?.options.scrollback).toBe(10000);
    expect(term?.options.allowProposedApi).toBe(true);
    expect(term?.unicode.activeVersion).toBe("11");
  });

  it("attaches the shown row at the fitted size and routes frames", async () => {
    const view = mount();
    mocks.fitSize.cols = 100;
    mocks.fitSize.rows = 30;
    view.show(agent);
    await flush();
    const [[args]] = calls("attach_terminal") as [[unknown]];
    expect(args).toMatchObject({ session: "proj-claude", cols: 100, rows: 30 });
    const channel = mocks.FakeChannel.instances[0];
    const term = mocks.FakeTerminal.instances[0];
    expect(channel && term).toBeTruthy();
    if (!channel || !term) return;
    send(channel, 0x00, 0x68, 0x69);
    expect(Array.from(term.written[0] ?? [])).toEqual([0x68, 0x69]);
    const before = term.resets;
    send(channel, 0x01);
    expect(term.resets).toBe(before + 1);
  });

  it("shows the exited bar from an exited frame and keeps the screen", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const channel = mocks.FakeChannel.instances[0];
    if (!channel) throw new Error("no channel");
    const json = new TextEncoder().encode('{"code":2}');
    channel.onmessage(new Uint8Array([0x02, ...json]).buffer);
    const bar = root.querySelector(".term-bar");
    expect(bar?.textContent).toContain("Exited (code 2)");
    const labels = [...root.querySelectorAll(".term-bar button")].map((b) => b.textContent);
    expect(labels).toEqual(["Relaunch", "Close"]);
    expect(mocks.FakeTerminal.instances[0]?.resets).toBe(1);
  });

  it("offers Restart for an exited command and plain Exited without a code", async () => {
    const view = mount();
    view.show(command);
    await flush();
    const channel = mocks.FakeChannel.instances[0];
    if (!channel) throw new Error("no channel");
    const json = new TextEncoder().encode('{"code":null}');
    channel.onmessage(new Uint8Array([0x02, ...json]).buffer);
    expect(root.querySelector(".term-bar")?.textContent).toContain("Exited");
    expect(root.querySelector(".term-bar")?.textContent).not.toContain("code");
    const restart = [...root.querySelectorAll<HTMLButtonElement>(".term-bar button")].find(
      (b) => b.textContent === "Restart",
    );
    restart?.click();
    expect(calls("restart_session")[0]).toEqual([{ session: "proj-cmd" }]);
  });

  it("shows the exited bar for a row that is already exited", async () => {
    const view = mount();
    view.show({ ...agent, state: { state: "exited", code: 7 } });
    await flush();
    expect(root.querySelector(".term-bar")?.textContent).toContain("Exited (code 7)");
  });

  it("shows Disconnected and reattaches fresh after Reconnect", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const channel = mocks.FakeChannel.instances[0];
    if (!channel) throw new Error("no channel");
    send(channel, 0x03);
    expect(root.querySelector(".term-bar")?.textContent).toContain("Disconnected");
    root.querySelector<HTMLButtonElement>(".term-bar button")?.click();
    await flush();
    expect(calls("reconnect")).toHaveLength(1);
    expect(calls("attach_terminal")).toHaveLength(2);
    expect(root.querySelector(".term-bar")?.hasAttribute("hidden")).toBe(true);
  });

  it("shows Reconnect when disconnected with nothing selected, and reattaches the row picked later", async () => {
    const view = mount();
    connection.value = { state: "disconnected", message: "gone" };
    expect(root.querySelector(".term-bar")?.hasAttribute("hidden")).toBe(false);
    expect(root.querySelector(".term-bar")?.textContent).toContain("Disconnected");
    root.querySelector<HTMLButtonElement>(".term-bar button")?.click();
    await flush();
    expect(calls("reconnect")).toHaveLength(1);
    expect(calls("attach_terminal")).toHaveLength(0);
    connection.value = { state: "connected", message: "" };
    view.show(agent);
    await flush();
    expect(calls("attach_terminal")).toHaveLength(1);
  });

  it("keeps the Disconnected bar and does not attach when another row is picked", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    connection.value = { state: "disconnected", message: "gone" };
    view.show(command);
    await flush();
    expect(calls("attach_terminal")).toHaveLength(1);
    expect(root.querySelector(".term-bar")?.textContent).toContain("Disconnected");
    root.querySelector<HTMLButtonElement>(".term-bar button")?.click();
    await flush();
    const attaches = calls("attach_terminal");
    expect(attaches).toHaveLength(2);
    expect(attaches[1]?.[0]).toMatchObject({ session: "proj-cmd" });
  });

  it("numbers attach and detach calls so the backend can drop stale ones", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    view.show(command);
    await flush();
    view.hide();
    await flush();
    const seqs = [...calls("attach_terminal"), ...calls("detach_terminal")].map((c) => (c[0] as { seq: number }).seq);
    expect(seqs).toHaveLength(3);
    expect(new Set(seqs).size).toBe(3);
    const attachSeqs = calls("attach_terminal").map((c) => (c[0] as { seq: number }).seq);
    expect(attachSeqs[1]).toBeGreaterThan(attachSeqs[0] ?? 0);
  });

  it("can't start a command whose project folder is missing", () => {
    const idle: Row = { ...command, state: { state: "notStarted" } };
    sidebar.value = {
      projects: [
        {
          slug: "p",
          name: "P",
          path: "/p",
          folderMissing: true,
          agents: [],
          commands: [idle],
          terminals: [],
          notes: [],
        },
      ],
      other: [],
    };
    mount().show(idle);
    expect(root.querySelector<HTMLButtonElement>(".term-bar button")?.disabled).toBe(true);
    sidebar.value = null;
  });

  it("uses JetBrains Mono and the window colours", () => {
    mount();
    const options = mocks.FakeTerminal.instances[0]?.options;
    expect(options?.fontFamily).toMatch(/^"JetBrains Mono"/);
    expect(options?.fontSize).toBe(13);
    // jsdom has no dark match, so this is the light theme.
    expect(options?.theme).toMatchObject({ background: "#fbfaf8", foreground: "#26231f", cursor: "#26231f" });
  });

  /** Records every assignment to the terminal's fontFamily option. */
  function recordFontFamily(): string[] {
    const options = mocks.FakeTerminal.instances[0]?.options;
    if (!options) throw new Error("setup");
    let current = options.fontFamily as string;
    const assigned: string[] = [];
    Object.defineProperty(options, "fontFamily", {
      get: () => current,
      set: (value: string) => {
        assigned.push(value);
        current = value;
      },
    });
    return assigned;
  }

  it("forces xterm to re-measure and refits once the font is ready", async () => {
    let fontReady: () => void = () => {};
    mocks.fontsReady.mockImplementation(() => new Promise<void>((r) => (fontReady = r)));
    const view = mount();
    view.show(agent);
    await flush();
    const assigned = recordFontFamily();
    const options = mocks.FakeTerminal.instances[0]?.options;
    const fitsBefore = mocks.fitCalls.fit;
    const proposesBefore = mocks.fitCalls.propose;
    fontReady();
    await flush();
    expect(assigned).toHaveLength(2);
    expect(assigned[0]).not.toMatch(/JetBrains/);
    expect(assigned[1]).toMatch(/^"JetBrains Mono"/);
    expect(options?.fontFamily).toMatch(/^"JetBrains Mono"/);
    expect(mocks.fitCalls.fit).toBeGreaterThan(fitsBefore);
    expect(mocks.fitCalls.propose).toBeGreaterThan(proposesBefore);
    expect(calls("resize_terminal")).toHaveLength(0); // same size: nothing sent
  });

  it("clears the texture atlas when the terminal has one", async () => {
    let fontReady: () => void = () => {};
    mocks.fontsReady.mockImplementation(() => new Promise<void>((r) => (fontReady = r)));
    mount();
    const term = mocks.FakeTerminal.instances[0] as unknown as { clearTextureAtlas?: () => void };
    term.clearTextureAtlas = vi.fn();
    fontReady();
    await flush();
    expect(term.clearTextureAtlas).toHaveBeenCalledTimes(1);
  });

  it("touches nothing when the view was disposed before the font was ready", async () => {
    let fontReady: () => void = () => {};
    mocks.fontsReady.mockImplementation(() => new Promise<void>((r) => (fontReady = r)));
    const view = mount();
    const assigned = recordFontFamily();
    const proposesBefore = mocks.fitCalls.propose;
    view.dispose();
    fontReady();
    await flush();
    expect(assigned).toHaveLength(0);
    expect(mocks.fitCalls.propose).toBe(proposesBefore);
  });

  it("re-measures once more when the font arrives after the wait timed out", async () => {
    let onLate: (() => void) | undefined;
    mocks.fontsReady.mockImplementation(async (_fonts?: unknown, _ms?: number, late?: () => void) => {
      onLate = late;
    });
    mount();
    await flush();
    const assigned = recordFontFamily();
    expect(onLate).toBeTypeOf("function");
    onLate?.();
    expect(assigned).toHaveLength(2);
    expect(assigned[1]).toMatch(/^"JetBrains Mono"/);
  });

  it("does not re-measure for a late font once disposed", async () => {
    let onLate: (() => void) | undefined;
    mocks.fontsReady.mockImplementation(async (_fonts?: unknown, _ms?: number, late?: () => void) => {
      onLate = late;
    });
    const view = mount();
    await flush();
    const assigned = recordFontFamily();
    view.dispose();
    onLate?.();
    expect(assigned).toHaveLength(0);
  });

  it("sends a resize when the font changes the fitted size", async () => {
    let fontReady: () => void = () => {};
    mocks.fontsReady.mockImplementation(() => new Promise<void>((r) => (fontReady = r)));
    const view = mount();
    view.show(agent);
    await flush();
    mocks.fitSize.cols = 100;
    fontReady();
    await flush();
    expect(calls("resize_terminal")).toEqual([[{ session: "proj-claude", cols: 100, rows: 24 }]]);
  });

  it("tells the backend the view size while nothing is attached", async () => {
    vi.useFakeTimers();
    let observed: (() => void) | undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          observed = cb;
        }
        observe(): void {}
        disconnect(): void {}
      },
    );
    mocks.fontsReady.mockReturnValue(new Promise<void>(() => {})); // only the observer reports here
    mount();
    mocks.fitSize.cols = 90;
    mocks.fitSize.rows = 33;
    observed?.();
    await vi.advanceTimersByTimeAsync(100);
    expect(calls("set_view_size")).toEqual([[{ cols: 90, rows: 33 }]]);
    expect(calls("resize_terminal")).toHaveLength(0);
  });

  it("ignores messages of a channel that was replaced", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    view.show(command);
    await flush();
    const [oldChannel, newChannel] = mocks.FakeChannel.instances;
    const term = mocks.FakeTerminal.instances[0];
    if (!oldChannel || !newChannel || !term) throw new Error("setup");
    send(oldChannel, 0x00, 0x41);
    expect(term.written).toHaveLength(0);
    send(newChannel, 0x00, 0x42);
    expect(term.written).toHaveLength(1);
    expect(calls("attach_terminal")).toHaveLength(2);
  });

  it("does not reattach the same running row, but does after it restarts", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    view.show({ ...agent, busy: true });
    await flush();
    expect(calls("attach_terminal")).toHaveLength(1);
    view.show({ ...agent, state: { state: "exited", code: 1 } });
    view.show(agent);
    await flush();
    expect(calls("attach_terminal")).toHaveLength(2);
  });

  it("detaches and does not attach a not-started row", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const idle = { ...command, state: { state: "notStarted" } } as Row;
    view.show(idle);
    await flush();
    expect(calls("detach_terminal")).toHaveLength(1);
    expect(calls("attach_terminal")).toHaveLength(1);
    expect(root.querySelector(".term-bar")?.textContent).toContain("Start");
    view.show(command);
    await flush();
    expect(calls("attach_terminal")).toHaveLength(2);
  });

  it("does not send input once the session exited", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const channel = mocks.FakeChannel.instances[0];
    if (!channel) throw new Error("no channel");
    channel.onmessage(new Uint8Array([0x02, ...new TextEncoder().encode('{"code":0}')]).buffer);
    mocks.FakeTerminal.instances[0]?.dataHandler("x");
    expect(calls("terminal_input")).toHaveLength(0);
  });

  it("dispose detaches the attached session", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    view.dispose();
    expect(calls("detach_terminal")).toHaveLength(1);
  });

  it("hide detaches", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    view.hide();
    await flush();
    expect(calls("detach_terminal")).toHaveLength(1);
  });

  it("sends input as UTF-8 bytes with the session header", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const term = mocks.FakeTerminal.instances[0];
    term?.dataHandler("é");
    term?.binaryHandler("ÿ");
    const inputs = mocks.invoke.mock.calls.filter((c) => c[0] === "terminal_input");
    expect(Array.from(inputs[0]?.[1] as Uint8Array)).toEqual([0xc3, 0xa9]);
    expect(inputs[0]?.[2]).toEqual({ headers: { session: "proj-claude" } });
    expect(Array.from(inputs[1]?.[1] as Uint8Array)).toEqual([0xff]);
  });

  it("sends Shift+Enter as ESC CR, once, and keeps xterm from sending a plain Enter", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const term = mocks.FakeTerminal.instances[0];
    if (!term) throw new Error("no terminal");
    const key = (type: string, init: KeyboardEventInit): boolean =>
      term.keyHandler(new KeyboardEvent(type, { key: "Enter", ...init }));

    expect(key("keydown", { shiftKey: true })).toBe(false);
    expect(key("keypress", { shiftKey: true })).toBe(false);
    expect(key("keyup", { shiftKey: true })).toBe(false);
    const inputs = calls("terminal_input");
    expect(inputs).toHaveLength(1);
    expect(Array.from(inputs[0]?.[0] as Uint8Array)).toEqual([0x1b, 0x0d]);
  });

  it("leaves plain Enter, other modifiers and other keys to xterm", async () => {
    const view = mount();
    view.show(agent);
    await flush();
    const term = mocks.FakeTerminal.instances[0];
    if (!term) throw new Error("no terminal");
    const key = (init: KeyboardEventInit): boolean => term.keyHandler(new KeyboardEvent("keydown", init));

    expect(key({ key: "Enter" })).toBe(true);
    expect(key({ key: "Enter", shiftKey: true, ctrlKey: true })).toBe(true);
    expect(key({ key: "Enter", shiftKey: true, altKey: true })).toBe(true);
    expect(key({ key: "Enter", shiftKey: true, metaKey: true })).toBe(true);
    expect(key({ key: "A", shiftKey: true })).toBe(true);
    expect(calls("terminal_input")).toHaveLength(0);
  });

  it("opens an OSC 8 hyperlink in the browser after confirming its real address", async () => {
    mount();
    const handler = mocks.FakeTerminal.instances[0]?.options.linkHandler as {
      activate: (event: MouseEvent, uri: string) => void;
    };
    handler.activate(new MouseEvent("click"), "https://example.com/a");
    await flush();
    expect(mocks.confirmAction).toHaveBeenCalledWith("Open Link", "https://example.com/a", "Open");
    expect(mocks.openUrl).toHaveBeenCalledWith("https://example.com/a");
  });

  it("does not open an OSC 8 hyperlink when the dialog is cancelled", async () => {
    mocks.confirmAction.mockResolvedValue(false);
    mount();
    const handler = mocks.FakeTerminal.instances[0]?.options.linkHandler as {
      activate: (event: MouseEvent, uri: string) => void;
    };
    handler.activate(new MouseEvent("click"), "https://example.com/a");
    await flush();
    expect(mocks.openUrl).not.toHaveBeenCalled();
  });

  it("refuses an OSC 8 hyperlink that is not http(s), without asking", async () => {
    mount();
    const handler = mocks.FakeTerminal.instances[0]?.options.linkHandler as {
      activate: (event: MouseEvent, uri: string) => void;
    };
    handler.activate(new MouseEvent("click"), "file:///etc/passwd");
    await flush();
    expect(mocks.confirmAction).not.toHaveBeenCalled();
    expect(mocks.openUrl).not.toHaveBeenCalled();
    expect(banner.value?.kind).toBe("error");
  });

  it("sends resize only when the size changed", async () => {
    vi.useFakeTimers();
    let observed: (() => void) | undefined;
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          observed = cb;
        }
        observe(): void {}
        disconnect(): void {}
      },
    );
    const view = mount();
    view.show(agent);
    await vi.advanceTimersByTimeAsync(0);
    observed?.();
    await vi.advanceTimersByTimeAsync(100);
    expect(calls("resize_terminal")).toHaveLength(0);
    mocks.fitSize.cols = 120;
    observed?.();
    await vi.advanceTimersByTimeAsync(100);
    expect(calls("resize_terminal")).toEqual([[{ session: "proj-claude", cols: 120, rows: 24 }]]);
    vi.useRealTimers();
  });

  it("covers the detail area on a version mismatch and restarts the daemon after confirming", async () => {
    mount();
    connection.value = { state: "versionMismatch", message: "x" };
    const text = root.querySelector(".term-mismatch")?.textContent ?? "";
    expect(text).toContain("Your sessions are still running in an older daemon. Finish your work in them, then quit.");
    root.querySelector<HTMLButtonElement>(".term-mismatch button")?.click();
    await flush();
    expect(mocks.confirmAction).toHaveBeenCalledWith(expect.any(String), expect.any(String), "Restart Daemon");
    expect(calls("restart_daemon")).toHaveLength(1);
    connection.value = { state: "connected", message: "" };
    expect(root.querySelector(".term-mismatch")?.hasAttribute("hidden")).toBe(true);
  });

  it("decodes frames the same way the view does", () => {
    expect(decodeFrame(new Uint8Array([0x03]).buffer)).toEqual({ kind: "disconnected" });
  });
});

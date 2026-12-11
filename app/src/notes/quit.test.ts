import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./drafts", () => ({ flush: vi.fn() }));
vi.mock("../dialogs", () => ({ confirmAction: vi.fn() }));
vi.mock("../ipc", () => ({
  api: { quit: vi.fn(), quitListenerReady: vi.fn(), quitReceived: vi.fn() },
  on: vi.fn(),
}));

import { confirmAction } from "../dialogs";
import { api, on } from "../ipc";
import { banner } from "../state";
import { flush, type SaveFailure } from "./drafts";
import { listenForQuit, SAVE_TIMEOUT_MS, saveBeforeQuit } from "./quit";

beforeEach(() => {
  vi.resetAllMocks();
  banner.value = null;
});

afterEach(() => {
  vi.useRealTimers();
});

describe("saveBeforeQuit", () => {
  it("quits when everything saved", async () => {
    vi.mocked(flush).mockResolvedValue([]);
    expect(await saveBeforeQuit()).toBe(true);
    expect(confirmAction).not.toHaveBeenCalled();
  });

  it("asks when a save failed", async () => {
    vi.mocked(flush).mockResolvedValue([{ id: "ms-p-note-1", name: "Ideas", error: "disk full" }]);
    for (const answer of [true, false]) {
      vi.mocked(confirmAction).mockResolvedValue(answer);
      expect(await saveBeforeQuit()).toBe(answer);
    }
    expect(confirmAction).toHaveBeenCalledWith(
      "Couldn't save Ideas",
      "disk full\n\nQuit anyway and lose the unsaved text?",
      "Quit Anyway",
    );
  });

  it("names every note that could not be saved", async () => {
    const failures: SaveFailure[] = [
      { id: "ms-p-note-1", name: "Ideas", error: "disk full" },
      { id: "ms-p-note-2", name: "Todo", error: "denied" },
    ];
    vi.mocked(flush).mockResolvedValue(failures);
    vi.mocked(confirmAction).mockResolvedValue(false);
    expect(await saveBeforeQuit()).toBe(false);
    expect(confirmAction).toHaveBeenCalledWith(
      "Couldn't save 2 notes",
      "Ideas: disk full\nTodo: denied\n\nQuit anyway and lose the unsaved text?",
      "Quit Anyway",
    );
  });

  it("asks when saving takes too long", async () => {
    vi.useFakeTimers();
    vi.mocked(flush).mockReturnValue(new Promise<SaveFailure[]>(() => {}));
    vi.mocked(confirmAction).mockResolvedValue(true);
    const result = saveBeforeQuit();
    await vi.advanceTimersByTimeAsync(SAVE_TIMEOUT_MS - 1);
    expect(confirmAction).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(await result).toBe(true);
    expect(confirmAction).toHaveBeenCalledWith(
      "Couldn't save your notes",
      "Saving is taking too long.\n\nQuit anyway and lose the unsaved text?",
      "Quit Anyway",
    );
    expect(SAVE_TIMEOUT_MS).toBe(5000);
  });

  it("does not ask when saving ends in time", async () => {
    vi.useFakeTimers();
    vi.mocked(flush).mockResolvedValue([]);
    expect(await saveBeforeQuit()).toBe(true);
    await vi.advanceTimersByTimeAsync(SAVE_TIMEOUT_MS);
    expect(confirmAction).not.toHaveBeenCalled();
  });
});

describe("listenForQuit", () => {
  async function listen(): Promise<() => void> {
    let handler: (() => void) | undefined;
    vi.mocked(on).mockImplementation(async (event, callback) => {
      expect(event).toBe("quit-requested");
      expect(api.quitListenerReady).not.toHaveBeenCalled();
      handler = callback as () => void;
      return (): void => {};
    });
    vi.mocked(api.quitListenerReady).mockResolvedValue(undefined);
    vi.mocked(api.quitReceived).mockResolvedValue(undefined);
    vi.mocked(api.quit).mockResolvedValue(undefined);
    await listenForQuit();
    expect(api.quitListenerReady).toHaveBeenCalledTimes(1);
    if (!handler) throw new Error("no listener");
    return handler;
  }

  it("says it received the request, saves, then quits", async () => {
    const request = await listen();
    vi.mocked(flush).mockImplementation(async () => {
      expect(api.quitReceived).toHaveBeenCalledTimes(1);
      return [];
    });
    request();
    await vi.waitFor(() => expect(api.quit).toHaveBeenCalledTimes(1));
  });

  it("stays open when the user keeps the unsaved text", async () => {
    const request = await listen();
    vi.mocked(flush).mockResolvedValue([{ id: "ms-p-note-1", name: "Ideas", error: "disk full" }]);
    vi.mocked(confirmAction).mockResolvedValue(false);
    request();
    await vi.waitFor(() => expect(confirmAction).toHaveBeenCalled());
    await Promise.resolve();
    expect(api.quit).not.toHaveBeenCalled();
  });

  it("answers a second request but handles only one at a time", async () => {
    const request = await listen();
    let finish: (failures: SaveFailure[]) => void = () => {};
    vi.mocked(flush).mockReturnValue(new Promise((resolve) => (finish = resolve)));
    request();
    request();
    expect(api.quitReceived).toHaveBeenCalledTimes(2);
    expect(flush).toHaveBeenCalledTimes(1);
    finish([]);
    await vi.waitFor(() => expect(api.quit).toHaveBeenCalledTimes(1));
  });

  it("puts a failed quit in the banner", async () => {
    const request = await listen();
    vi.mocked(flush).mockResolvedValue([]);
    vi.mocked(api.quit).mockRejectedValue(new Error("nope"));
    request();
    await vi.waitFor(() => expect(banner.value).toEqual({ kind: "error", text: "Error: nope" }));
  });
});

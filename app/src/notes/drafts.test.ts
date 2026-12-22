import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../ipc";
import { banner } from "../state";
import {
  discard,
  draftOf,
  edit,
  flush,
  flushAndReport,
  keepOnly,
  resetDrafts,
  retitle,
  SAVE_DELAY_MS,
  unsaved,
} from "./drafts";

vi.mock("../ipc", () => ({ api: { writeNote: vi.fn() } }));

const writeNote = vi.mocked(api.writeNote);
const n = { id: "ms-p-note-1", project: "p", name: "Todo" };
const m = { id: "ms-p-note-2", project: "p", name: "Ideas" };

describe("drafts", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    writeNote.mockReset();
    writeNote.mockResolvedValue(undefined);
    banner.value = null;
    resetDrafts();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("saves 500 ms after the last change", async () => {
    edit(n, "a");
    await vi.advanceTimersByTimeAsync(300);
    edit(n, "ab");
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS - 1);
    expect(writeNote).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(writeNote).toHaveBeenCalledTimes(1);
    expect(writeNote).toHaveBeenCalledWith("p", n.id, "ab");
    expect(unsaved.value.size).toBe(0);
  });

  it("saves cleared text", async () => {
    edit(n, "x");
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    edit(n, "");
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(writeNote).toHaveBeenLastCalledWith("p", n.id, "");
  });

  it("flush saves at once and reports nothing on success", async () => {
    edit(n, "a");
    expect(await flush()).toEqual([]);
    expect(writeNote).toHaveBeenCalledWith("p", n.id, "a");
    expect(unsaved.value.size).toBe(0);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(writeNote).toHaveBeenCalledTimes(1);
  });

  it("flush reports failures and keeps the text", async () => {
    writeNote.mockRejectedValue("disk full");
    edit(n, "a");
    expect(await flush()).toEqual([{ id: n.id, name: "Todo", error: "disk full" }]);
    expect(draftOf(n.id)).toBe("a");
    expect(unsaved.value.has(n.id)).toBe(true);
    expect(banner.value).toBeNull();
  });

  it("a failed timed save shows the banner and is retried by the next flush", async () => {
    writeNote.mockRejectedValueOnce("disk full");
    edit(n, "a");
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(banner.value).toEqual({ kind: "error", text: "Couldn't save Todo: disk full" });
    expect(unsaved.value.has(n.id)).toBe(true);
    expect(await flush()).toEqual([]);
    expect(writeNote).toHaveBeenCalledTimes(2);
    expect(unsaved.value.size).toBe(0);
  });

  it("text typed during a save stays unsaved", async () => {
    let finish: () => void = () => {};
    writeNote.mockReturnValueOnce(new Promise<void>((resolve) => (finish = resolve)));
    edit(n, "a");
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    edit(n, "ab");
    finish();
    await vi.advanceTimersByTimeAsync(0);
    expect(unsaved.value.has(n.id)).toBe(true);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(writeNote).toHaveBeenLastCalledWith("p", n.id, "ab");
    expect(unsaved.value.size).toBe(0);
  });

  it("keepOnly discards the drafts of notes that are gone", async () => {
    edit(n, "a");
    edit(m, "b");
    keepOnly(new Set([m.id]));
    expect(draftOf(n.id)).toBeUndefined();
    expect(draftOf(m.id)).toBe("b");
    expect([...unsaved.value]).toEqual([m.id]);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(writeNote).toHaveBeenCalledTimes(1);
    expect(writeNote).toHaveBeenCalledWith("p", m.id, "b");
  });

  it("discard drops the text and the pending save", async () => {
    edit(n, "a");
    discard(n.id);
    await vi.advanceTimersByTimeAsync(SAVE_DELAY_MS);
    expect(writeNote).not.toHaveBeenCalled();
    expect(await flush()).toEqual([]);
    expect(draftOf(n.id)).toBeUndefined();
  });

  it("flush saves several notes", async () => {
    edit(n, "a");
    edit(m, "b");
    expect(await flush()).toEqual([]);
    expect(writeNote).toHaveBeenCalledWith("p", n.id, "a");
    expect(writeNote).toHaveBeenCalledWith("p", m.id, "b");
  });
  it("flush saves text typed while its own save is in flight", async () => {
    let finish: () => void = () => {};
    writeNote.mockReturnValueOnce(new Promise<void>((resolve) => (finish = resolve)));
    edit(n, "a");
    const done = flush();
    edit(n, "ab");
    finish();
    expect(await done).toEqual([]);
    expect(writeNote).toHaveBeenLastCalledWith("p", n.id, "ab");
    expect(unsaved.value.size).toBe(0);
  });

  it("flush covers a note edited after it started", async () => {
    let finish: () => void = () => {};
    writeNote.mockReturnValueOnce(new Promise<void>((resolve) => (finish = resolve)));
    edit(n, "a");
    const done = flush();
    edit(m, "x");
    finish();
    expect(await done).toEqual([]);
    expect(writeNote).toHaveBeenCalledWith("p", n.id, "a");
    expect(writeNote).toHaveBeenCalledWith("p", m.id, "x");
    expect(unsaved.value.size).toBe(0);
  });

  it("flush does not loop on a note that keeps failing", async () => {
    writeNote.mockRejectedValue("disk full");
    edit(n, "a");
    expect(await flush()).toEqual([{ id: n.id, name: "Todo", error: "disk full" }]);
    expect(writeNote).toHaveBeenCalledTimes(1);
  });

  it("retitle makes later failures use the current name", async () => {
    writeNote.mockRejectedValue(new Error("disk full"));
    edit(n, "a");
    retitle({ ...n, name: "New" });
    const failures = await flush();
    expect(failures.map((f) => f.name)).toEqual(["New"]);
  });

  it("retitle ignores a note with no unsaved text", () => {
    retitle({ ...n, name: "New" });
    expect(unsaved.value.size).toBe(0);
  });

  it("flushAndReport puts each failure in the banner", async () => {
    writeNote.mockRejectedValue(new Error("disk full"));
    edit(n, "a");
    edit(m, "b");
    await flushAndReport();
    expect(banner.value).toEqual({
      kind: "error",
      text: "Couldn't save Todo: disk full\nCouldn't save Ideas: disk full",
    });
  });

  it("flushAndReport leaves the banner alone when everything saved", async () => {
    edit(n, "a");
    await flushAndReport();
    expect(banner.value).toBeNull();
  });
});

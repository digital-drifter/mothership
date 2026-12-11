import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../ipc";
import { banner } from "../state";
import { draftOf, edit, resetDrafts } from "./drafts";
import { mountNotes, type NotesView } from "./view";

vi.mock("../ipc", () => ({ api: { readNote: vi.fn(), writeNote: vi.fn() } }));

const readNote = vi.mocked(api.readNote);
const writeNote = vi.mocked(api.writeNote);
const a = { id: "ms-p-note-1", project: "p", name: "Todo" };
const b = { id: "ms-p-note-2", project: "p", name: "Ideas" };

function deferred<T>(): { promise: Promise<T>; resolve: (v: T) => void } {
  let resolve!: (v: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

describe("notes view", () => {
  let root: HTMLElement;
  let view: NotesView;
  const area = (): HTMLTextAreaElement => root.querySelector("textarea.note-editor") as HTMLTextAreaElement;
  const type = (text: string): void => {
    area().value = text;
    area().dispatchEvent(new Event("input"));
  };

  beforeEach(() => {
    vi.useFakeTimers();
    readNote.mockReset();
    writeNote.mockReset();
    writeNote.mockResolvedValue(undefined);
    banner.value = null;
    resetDrafts();
    root = document.createElement("div");
    document.body.append(root);
    view = mountNotes(root);
  });
  afterEach(() => {
    view.dispose();
    root.remove();
    vi.useRealTimers();
  });

  it("loads the note and becomes editable", async () => {
    const read = deferred<string>();
    readNote.mockReturnValue(read.promise);
    view.show(a);
    expect(area().readOnly).toBe(true);
    expect(area().getAttribute("aria-label")).toBe("Todo");
    expect(area().spellcheck).toBe(false);
    expect(readNote).toHaveBeenCalledWith("p", a.id);
    read.resolve("hi");
    await vi.advanceTimersByTimeAsync(0);
    expect(area().value).toBe("hi");
    expect(area().readOnly).toBe(false);
  });

  it("typing records the text", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("hello");
    expect(draftOf(a.id)).toBe("hello");
  });

  it("Tab inserts a tab at the cursor instead of leaving the editor", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("ab");
    area().setSelectionRange(1, 1);
    const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    area().dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
    expect(area().value).toBe("a\tb");
    expect(area().selectionStart).toBe(2);
    expect(draftOf(a.id)).toBe("a\tb");
  });

  it("Shift+Tab and modified Tab still move focus out", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("ab");
    for (const init of [{ shiftKey: true }, { ctrlKey: true }, { altKey: true }, { metaKey: true }]) {
      const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true, ...init });
      area().dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
    }
    expect(area().value).toBe("ab");
  });

  it("Tab does nothing to a note that is still loading", () => {
    readNote.mockReturnValue(deferred<string>().promise);
    view.show(a);
    const event = new KeyboardEvent("keydown", { key: "Tab", cancelable: true });
    area().dispatchEvent(event);
    expect(event.defaultPrevented).toBe(false);
    expect(area().value).toBe("");
  });

  it("drops a stale load", async () => {
    const first = deferred<string>();
    readNote.mockReturnValueOnce(first.promise).mockResolvedValueOnce("fresh");
    view.show(a);
    view.show(b);
    await vi.advanceTimersByTimeAsync(0);
    expect(area().value).toBe("fresh");
    first.resolve("old");
    await vi.advanceTimersByTimeAsync(0);
    expect(area().value).toBe("fresh");
    expect(area().getAttribute("aria-label")).toBe("Ideas");
  });

  it("drops a load that finishes after hide", async () => {
    const read = deferred<string>();
    readNote.mockReturnValue(read.promise);
    view.show(a);
    view.hide();
    read.resolve("late");
    await vi.advanceTimersByTimeAsync(0);
    expect(area().value).toBe("");
    expect(area().readOnly).toBe(true);
  });

  it("shows unsaved text instead of loading", async () => {
    writeNote.mockRejectedValue(new Error("disk full"));
    readNote.mockResolvedValue("from disk");
    edit(a, "draft");
    view.show(b);
    await vi.advanceTimersByTimeAsync(0);
    readNote.mockClear();
    view.show(a);
    expect(area().value).toBe("draft");
    expect(area().readOnly).toBe(false);
    expect(readNote).not.toHaveBeenCalled();
  });

  it("showing the same note again keeps the text and cursor", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("hello");
    area().selectionStart = 2;
    area().selectionEnd = 2;
    view.show({ ...a, name: "Renamed" });
    expect(area().value).toBe("hello");
    expect(area().selectionStart).toBe(2);
    expect(readNote).toHaveBeenCalledTimes(1);
    expect(area().getAttribute("aria-label")).toBe("Renamed");
  });

  it("a failed save after a rename names the note by its new name", async () => {
    readNote.mockResolvedValue("");
    writeNote.mockRejectedValue(new Error("disk full"));
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("x");
    view.show({ ...a, name: "Renamed" });
    await vi.advanceTimersByTimeAsync(500);
    expect(banner.value?.text).toBe("Couldn't save Renamed: disk full");
  });

  it("a failed load stays read-only and shows the banner", async () => {
    readNote.mockRejectedValue("not valid UTF-8");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    expect(banner.value).toEqual({ kind: "error", text: "Couldn't open Todo: not valid UTF-8" });
    expect(area().value).toBe("");
    expect(area().readOnly).toBe(true);
  });

  it("switching away saves at once", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("hello");
    view.show(b);
    await vi.advanceTimersByTimeAsync(0);
    expect(writeNote).toHaveBeenCalledWith("p", a.id, "hello");
  });

  it("hiding saves at once and hides the editor", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("hello");
    view.hide();
    await vi.advanceTimersByTimeAsync(0);
    expect(writeNote).toHaveBeenCalledWith("p", a.id, "hello");
    expect(root.hidden).toBe(true);
  });

  it("a save that fails while switching away goes to the banner", async () => {
    readNote.mockResolvedValue("");
    writeNote.mockRejectedValue(new Error("disk full"));
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("hello");
    view.show(b);
    await vi.advanceTimersByTimeAsync(0);
    expect(banner.value?.text).toBe("Couldn't save Todo: disk full");
  });

  it("focus focuses the editor", async () => {
    readNote.mockResolvedValue("");
    view.show(a);
    view.focus();
    expect(document.activeElement).toBe(area());
  });

  it("hiding twice does not retry a failing save", async () => {
    readNote.mockResolvedValue("");
    writeNote.mockRejectedValue(new Error("disk full"));
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    type("hello");
    view.hide();
    await vi.advanceTimersByTimeAsync(0);
    banner.value = null;
    view.hide();
    await vi.advanceTimersByTimeAsync(0);
    expect(writeNote).toHaveBeenCalledTimes(1);
    expect(banner.value).toBeNull();
  });

  it("a failed load shows the bare error text", async () => {
    readNote.mockRejectedValue(new Error("not valid UTF-8"));
    view.show(a);
    await vi.advanceTimersByTimeAsync(0);
    expect(banner.value?.text).toBe("Couldn't open Todo: not valid UTF-8");
  });
});

import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./drafts", () => ({ flush: vi.fn() }));
vi.mock("../dialogs", () => ({ confirmAction: vi.fn() }));

import { confirmAction } from "../dialogs";
import { flush } from "./drafts";
import { saveBeforeQuit } from "./quit";

beforeEach(() => {
  vi.resetAllMocks();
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
});

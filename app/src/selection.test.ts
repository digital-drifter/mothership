import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./ipc", () => ({ api: { addNote: vi.fn() } }));
vi.mock("./dialogs", () => ({ promptText: vi.fn(), confirmAction: vi.fn() }));
vi.mock("./notes/drafts", () => ({ discard: vi.fn() }));

import * as dialogs from "./dialogs";
import { api } from "./ipc";
import type { Row } from "./ipc";
import { followSelection } from "./selection";
import { newNote } from "./sidebar/actions";
import { focusNote, selected, sidebar } from "./state";

const noteRow: Row = {
  id: "ms-p-note-1",
  kind: "note",
  name: "Ideas",
  state: { state: "notStarted" },
  busy: false,
  commandSlug: null,
};

describe("followSelection", () => {
  const terminal = { show: vi.fn(), hide: vi.fn(), focus: vi.fn(), dispose: vi.fn() };
  const notes = { show: vi.fn(), hide: vi.fn(), focus: vi.fn(), dispose: vi.fn() };
  beforeEach(() => {
    vi.clearAllMocks();
    selected.value = null;
    focusNote.value = null;
  });

  it("focuses a new note even when the sidebar already lists it", async () => {
    followSelection(terminal, notes);
    const section = { slug: "p", name: "P", path: "/p", folderMissing: false, agents: [], commands: [], terminals: [], notes: [noteRow] };
    sidebar.value = { projects: section ? [section] : [], other: [] };
    vi.mocked(dialogs.promptText).mockResolvedValue("Ideas");
    vi.mocked(api.addNote).mockResolvedValue(noteRow.id);
    await newNote(section);
    expect(notes.show).toHaveBeenCalledWith({ id: noteRow.id, project: "p", name: "Ideas" });
    expect(notes.focus).toHaveBeenCalledTimes(1);
    expect(focusNote.value).toBeNull();
    expect(terminal.hide).toHaveBeenCalled();
  });
});

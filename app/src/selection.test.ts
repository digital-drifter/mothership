import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("./ipc", () => ({ api: { addNote: vi.fn() } }));
vi.mock("./dialogs", () => ({ promptText: vi.fn(), confirmAction: vi.fn() }));
vi.mock("./notes/drafts", () => ({ discard: vi.fn(), keepOnly: vi.fn() }));

import * as dialogs from "./dialogs";
import { api } from "./ipc";
import type { Row } from "./ipc";
import { keepOnly } from "./notes/drafts";
import { dropDraftsOfGoneNotes, followSelection } from "./selection";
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

describe("dropDraftsOfGoneNotes", () => {
  it("keeps only the drafts of notes still in the sidebar", () => {
    sidebar.value = null;
    vi.mocked(keepOnly).mockClear();
    dropDraftsOfGoneNotes();
    expect(keepOnly).not.toHaveBeenCalled();
    const other: Row = { ...noteRow, id: "ms-q-note-2" };
    const section = (slug: string, notes: Row[]) => ({ slug, name: slug, path: "/", folderMissing: false, agents: [], commands: [], terminals: [], notes });
    sidebar.value = { projects: [section("p", [noteRow]), section("q", [other])], other: [] };
    expect(keepOnly).toHaveBeenLastCalledWith(new Set([noteRow.id, other.id]));
    sidebar.value = { projects: [section("q", [other])], other: [] };
    expect(keepOnly).toHaveBeenLastCalledWith(new Set([other.id]));
  });
});

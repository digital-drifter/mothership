import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ProjectSection, Row } from "./ipc";
import { openRow } from "./project";
import { followSelection } from "./selection";
import { focusRow, selected, sidebar } from "./state";

const termRow: Row = {
  id: "ms-p-term-1",
  kind: "terminal",
  name: "shell",
  state: { state: "notStarted" },
  busy: false,
  commandSlug: null,
};

function show(terminals: Row[]): void {
  const section: ProjectSection = {
    slug: "p",
    name: "P",
    path: "/p",
    folderMissing: false,
    agents: [],
    commands: [],
    terminals,
    notes: [],
  };
  sidebar.value = { projects: [section], other: [] };
}

// Mounted once, as in the app: a second follower would take the focus requests of the first.
const terminal = { show: vi.fn(), hide: vi.fn(), focus: vi.fn(), dispose: vi.fn() };
const notes = { show: vi.fn(), hide: vi.fn(), focus: vi.fn(), dispose: vi.fn() };
followSelection(terminal, notes);

describe("openRow", () => {
  beforeEach(() => {
    selected.value = null;
    focusRow.value = null;
    show([termRow]);
    vi.clearAllMocks();
  });

  it("focuses a running session, also when it is already shown", () => {
    openRow(termRow.id);
    expect(terminal.focus).not.toHaveBeenCalled(); // not running
    show([{ ...termRow, state: { state: "running" } }]);
    openRow(termRow.id);
    expect(terminal.focus).toHaveBeenCalledTimes(1);
    openRow(termRow.id);
    expect(terminal.focus).toHaveBeenCalledTimes(2);
    expect(focusRow.value).toBeNull();
  });

  it("waits for a session the sidebar does not list yet", () => {
    openRow("new");
    expect(terminal.focus).not.toHaveBeenCalled();
    show([{ ...termRow, id: "new", state: { state: "running" } }]);
    expect(terminal.focus).toHaveBeenCalledTimes(1);
  });
});

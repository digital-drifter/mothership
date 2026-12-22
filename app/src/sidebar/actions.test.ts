import { beforeEach, describe, expect, test, vi } from "vitest";

vi.mock("../ipc", () => ({
  api: {
    getSidebar: vi.fn(),
    addProject: vi.fn(),
    renameProject: vi.fn(),
    changeProjectFolder: vi.fn(),
    removeProject: vi.fn(),
    addCommand: vi.fn(),
    editCommand: vi.fn(),
    deleteCommand: vi.fn(),
    getCommand: vi.fn(),
    startCommand: vi.fn(),
    stopSession: vi.fn(),
    restartSession: vi.fn(),
    closeSession: vi.fn(),
    renameSession: vi.fn(),
    newAgent: vi.fn(),
    newCustomAgent: vi.fn(),
    newTerminal: vi.fn(),
    addNote: vi.fn(),
    renameNote: vi.fn(),
    deleteNote: vi.fn(),
  },
}));
vi.mock("../notes/drafts", () => ({ discard: vi.fn() }));
vi.mock("../dialogs", () => ({
  promptText: vi.fn(),
  editCommand: vi.fn(),
  customAgent: vi.fn(),
  confirmAction: vi.fn(),
  pickFolder: vi.fn(),
}));

import * as dialogs from "../dialogs";
import type { ProjectSection, Row } from "../ipc";
import { api } from "../ipc";
import { discard } from "../notes/drafts";
import { activeProject, banner, focusRow, selected, sidebar, stopping } from "../state";
import * as actions from "./actions";

const mocked = <T>(fn: T): ReturnType<typeof vi.fn> => fn as unknown as ReturnType<typeof vi.fn>;

function row(over: Partial<Row> = {}): Row {
  return {
    id: "p-agent-1",
    kind: "agent",
    name: "Claude Code",
    state: { state: "running" },
    busy: false,
    commandSlug: null,
    ...over,
  };
}

function section(over: Partial<ProjectSection> = {}): ProjectSection {
  return {
    slug: "p",
    name: "Proj",
    path: "/p",
    folderMissing: false,
    agents: [],
    commands: [],
    terminals: [],
    notes: [],
    ...over,
  };
}

beforeEach(() => {
  vi.resetAllMocks();
  banner.value = null;
  selected.value = null;
  focusRow.value = null;
});

describe("sidebar actions", () => {
  test("add project picks a folder then adds it", async () => {
    mocked(dialogs.pickFolder).mockResolvedValue("/x");
    await actions.addProject();
    expect(api.addProject).toHaveBeenCalledWith("/x");
  });

  test("add project does nothing when the picker is cancelled", async () => {
    mocked(dialogs.pickFolder).mockResolvedValue(null);
    await actions.addProject();
    expect(api.addProject).not.toHaveBeenCalled();
  });

  test("a rejecting folder picker shows in the banner", async () => {
    mocked(dialogs.pickFolder).mockRejectedValue("picker broke");
    await actions.addProject();
    expect(banner.value).toEqual({ kind: "error", text: "picker broke" });
  });

  test("a backend error shows in the banner", async () => {
    mocked(dialogs.pickFolder).mockResolvedValue("/x");
    mocked(api.addProject).mockRejectedValue("already added");
    await actions.addProject();
    expect(banner.value).toEqual({ kind: "error", text: "already added" });
  });

  test("rename project prompts prefilled", async () => {
    mocked(dialogs.promptText).mockResolvedValue("New");
    await actions.renameProject(section());
    expect(dialogs.promptText).toHaveBeenCalledWith(expect.objectContaining({ value: "Proj" }));
    expect(api.renameProject).toHaveBeenCalledWith("p", "New");
  });

  test("change folder uses the picker", async () => {
    mocked(dialogs.pickFolder).mockResolvedValue("/new");
    await actions.changeFolder(section());
    expect(api.changeProjectFolder).toHaveBeenCalledWith("p", "/new");
  });

  test("remove project warns when sessions are running", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    await actions.removeProject(section({ agents: [row()] }));
    const detail = mocked(dialogs.confirmAction).mock.calls[0]?.[1] as string;
    expect(detail).toContain("Its process is still running and will be ended.");
    expect(api.removeProject).toHaveBeenCalledWith("p");
  });

  test("remove project has no running warning when idle, and cancel stops it", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(false);
    await actions.removeProject(section());
    const detail = mocked(dialogs.confirmAction).mock.calls[0]?.[1] as string;
    expect(detail).not.toContain("still running");
    expect(api.removeProject).not.toHaveBeenCalled();
  });

  test("delete command confirms with the running warning", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    const cmd = row({ kind: "command", commandSlug: "dev", id: "p-cmd-dev" });
    await actions.deleteCommand(section(), cmd);
    const detail = mocked(dialogs.confirmAction).mock.calls[0]?.[1] as string;
    expect(detail).toContain("Its process is still running and will be ended.");
    expect(api.deleteCommand).toHaveBeenCalledWith("p", "dev");
  });

  test("delete command of a stopped command still confirms, without the warning", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    const cmd = row({ kind: "command", commandSlug: "dev", state: { state: "notStarted" } });
    await actions.deleteCommand(section(), cmd);
    const detail = mocked(dialogs.confirmAction).mock.calls[0]?.[1];
    expect(String(detail ?? "")).not.toContain("still running");
    expect(api.deleteCommand).toHaveBeenCalled();
  });

  test("restart asks for a running agent or terminal, not for a command or an ended session", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(false);
    await actions.restartSession(row());
    expect(api.restartSession).not.toHaveBeenCalled();
    await actions.restartSession(row({ kind: "command" }));
    await actions.restartSession(row({ state: { state: "exited", code: 1 } }));
    expect(dialogs.confirmAction).toHaveBeenCalledTimes(1);
    expect(api.restartSession).toHaveBeenCalledTimes(2);
  });

  test("a session is marked stopping until Stop is done, and stopped once", async () => {
    let end: () => void = () => undefined;
    mocked(api.stopSession).mockReturnValue(new Promise<void>((resolve) => (end = resolve)));
    const first = actions.stopSession(row());
    await actions.stopSession(row());
    expect(api.stopSession).toHaveBeenCalledTimes(1);
    expect(stopping.value.has("p-agent-1")).toBe(true);
    end();
    await first;
    expect(stopping.value.size).toBe(0);
    mocked(api.stopSession).mockRejectedValue("boom");
    await actions.stopSession(row());
    expect(stopping.value.size).toBe(0);
    expect(banner.value?.text).toBe("boom");
  });

  test("a new project is shown, and a new command selected", async () => {
    const added = row({ id: "p-cmd-web", kind: "command", commandSlug: "web", state: { state: "notStarted" } });
    mocked(dialogs.pickFolder).mockResolvedValue("/p");
    mocked(api.addProject).mockResolvedValue("p");
    mocked(api.getSidebar).mockResolvedValue({ projects: [section({ commands: [added] })], other: [] });
    await actions.addProject();
    expect(activeProject.value).toBe("p");
    selected.value = null;
    mocked(dialogs.editCommand).mockResolvedValue({ name: "Web", run: "x", directory: "", autostart: false });
    mocked(api.addCommand).mockResolvedValue("web");
    await actions.newCommand(section());
    expect(selected.value).toBe("p-cmd-web");
    sidebar.value = null;
  });

  test("close asks only when running", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    await actions.closeSession(row({ state: { state: "exited", code: 0 } }));
    expect(dialogs.confirmAction).not.toHaveBeenCalled();
    expect(api.closeSession).toHaveBeenCalledWith("p-agent-1");

    vi.resetAllMocks();
    mocked(dialogs.confirmAction).mockResolvedValue(false);
    await actions.closeSession(row());
    expect(dialogs.confirmAction).toHaveBeenCalled();
    expect(api.closeSession).not.toHaveBeenCalled();
  });

  test("new agent prompts with the agent's name and selects the new session", async () => {
    mocked(dialogs.promptText).mockResolvedValue("My Claude");
    mocked(api.newAgent).mockResolvedValue("p-agent-9");
    await actions.newAgent(section(), { id: "claude", name: "Claude Code", enabled: true });
    expect(dialogs.promptText).toHaveBeenCalledWith(expect.objectContaining({ value: "Claude Code" }));
    expect(api.newAgent).toHaveBeenCalledWith("p", "claude", "My Claude");
    expect(selected.value).toBe("p-agent-9");
  });

  test("custom agent", async () => {
    mocked(dialogs.customAgent).mockResolvedValue({ name: "n", run: "r" });
    mocked(api.newCustomAgent).mockResolvedValue("p-agent-2");
    await actions.newCustomAgent(section());
    expect(api.newCustomAgent).toHaveBeenCalledWith("p", "n", "r");
  });

  test("new terminal selects it", async () => {
    mocked(api.newTerminal).mockResolvedValue("p-term-1");
    await actions.newTerminal(section());
    expect(selected.value).toBe("p-term-1");
  });

  test("new command uses the command form", async () => {
    mocked(dialogs.editCommand).mockResolvedValue({
      name: "dev",
      run: "npm run dev",
      directory: "",
      autostart: true,
    });
    await actions.newCommand(section());
    expect(api.addCommand).toHaveBeenCalledWith("p", "dev", "npm run dev", "", true);
  });

  test("edit command loads the saved command first", async () => {
    const saved = { slug: "dev", name: "dev", run: "a", autostart: false, directory: null };
    mocked(api.getCommand).mockResolvedValue(saved);
    mocked(dialogs.editCommand).mockResolvedValue({
      name: "dev2",
      run: "b",
      directory: "src",
      autostart: true,
    });
    await actions.editCommand(section(), row({ kind: "command", commandSlug: "dev" }));
    expect(dialogs.editCommand).toHaveBeenCalledWith(saved);
    expect(api.editCommand).toHaveBeenCalledWith("p", "dev", "dev2", "b", "src", true);
  });

  test("rename session prompts prefilled", async () => {
    mocked(dialogs.promptText).mockResolvedValue("Other");
    await actions.renameSession(row());
    expect(dialogs.promptText).toHaveBeenCalledWith(expect.objectContaining({ value: "Claude Code" }));
    expect(api.renameSession).toHaveBeenCalledWith("p-agent-1", "Other");
  });

  test("dispatchRowAction routes menu ids", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    const cmd = row({ kind: "command", commandSlug: "dev", state: { state: "notStarted" } });
    await actions.runCommandAction("start", section(), cmd);
    expect(api.startCommand).toHaveBeenCalledWith("p", "dev");
    await actions.runCommandAction("stop", section(), cmd);
    expect(api.stopSession).toHaveBeenCalledWith(cmd.id);
    await actions.runCommandAction("restart", section(), cmd);
    expect(api.restartSession).toHaveBeenCalledWith(cmd.id);
  });

  test("new note creates it, selects it and asks for focus", async () => {
    mocked(dialogs.promptText).mockResolvedValue("Ideas");
    mocked(api.addNote).mockResolvedValue("ms-p-note-1");
    await actions.newNote(section());
    expect(dialogs.promptText).toHaveBeenCalledWith({ title: "New Note", label: "Name", confirm: "Create" });
    expect(api.addNote).toHaveBeenCalledWith("p", "Ideas");
    expect(selected.value).toBe("ms-p-note-1");
    expect(focusRow.value).toBe("ms-p-note-1");
  });

  test("new note does nothing when the prompt is cancelled", async () => {
    mocked(dialogs.promptText).mockResolvedValue(null);
    await actions.newNote(section());
    expect(api.addNote).not.toHaveBeenCalled();
    expect(selected.value).toBeNull();
  });

  test("rename note prompts with the current name", async () => {
    mocked(dialogs.promptText).mockResolvedValue("New");
    await actions.renameNote(section(), row({ kind: "note", id: "ms-p-note-1", name: "Old" }));
    expect(dialogs.promptText).toHaveBeenCalledWith(expect.objectContaining({ value: "Old" }));
    expect(api.renameNote).toHaveBeenCalledWith("p", "ms-p-note-1", "New");
  });

  test("delete note confirms, then discards the draft and deletes", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    const note = row({ kind: "note", id: "ms-p-note-1", name: "Ideas" });
    selected.value = note.id;
    await actions.deleteNote(section(), note);
    expect(dialogs.confirmAction).toHaveBeenCalledWith(
      "Delete Ideas?",
      "The note's text is deleted for good.",
      "Delete",
    );
    expect(discard).toHaveBeenCalledWith("ms-p-note-1");
    expect(api.deleteNote).toHaveBeenCalledWith("p", "ms-p-note-1");
    expect(mocked(discard).mock.invocationCallOrder[0]).toBeLessThan(
      mocked(api.deleteNote).mock.invocationCallOrder[0] as number,
    );
    expect(selected.value).toBeNull();
  });

  test("delete note keeps another selection", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    selected.value = "other";
    await actions.deleteNote(section(), row({ kind: "note", id: "ms-p-note-1" }));
    expect(selected.value).toBe("other");
  });

  test("delete note does nothing when declined", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(false);
    await actions.deleteNote(section(), row({ kind: "note", id: "ms-p-note-1" }));
    expect(discard).not.toHaveBeenCalled();
    expect(api.deleteNote).not.toHaveBeenCalled();
  });

  test("runNoteAction dispatches rename and delete", async () => {
    mocked(dialogs.promptText).mockResolvedValue("N");
    const note = row({ kind: "note", id: "ms-p-note-1" });
    await actions.runNoteAction("rename", section(), note);
    expect(api.renameNote).toHaveBeenCalled();
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    await actions.runNoteAction("delete", section(), note);
    expect(api.deleteNote).toHaveBeenCalled();
  });

  test("remove project says its notes are deleted for good", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    const note = (id: string): Row => row({ kind: "note", id });
    await actions.removeProject(section({ notes: [note("n1"), note("n2")] }));
    expect(mocked(dialogs.confirmAction).mock.calls[0]?.[1]).toContain("Its 2 notes are deleted for good.");
    expect(discard).toHaveBeenCalledWith("n1");
    expect(discard).toHaveBeenCalledWith("n2");
    expect(api.removeProject).toHaveBeenCalledWith("p");
    mocked(dialogs.confirmAction).mockClear();
    await actions.removeProject(section({ notes: [note("n1")] }));
    expect(mocked(dialogs.confirmAction).mock.calls[0]?.[1]).toContain("Its note is deleted for good.");
    mocked(dialogs.confirmAction).mockClear();
    await actions.removeProject(section());
    expect(mocked(dialogs.confirmAction).mock.calls[0]?.[1]).not.toContain("deleted for good");
  });

  test("remove project discards drafts only once the project is removed", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(true);
    mocked(api.removeProject).mockRejectedValueOnce(new Error("nope"));
    await actions.removeProject(section({ notes: [row({ kind: "note", id: "n1" })] }));
    expect(discard).not.toHaveBeenCalled();
    mocked(api.removeProject).mockImplementationOnce(async () => {
      expect(discard).not.toHaveBeenCalled();
    });
    await actions.removeProject(section({ notes: [row({ kind: "note", id: "n1" })] }));
    expect(discard).toHaveBeenCalledWith("n1");
  });

  test("remove project keeps drafts when declined", async () => {
    mocked(dialogs.confirmAction).mockResolvedValue(false);
    await actions.removeProject(section({ notes: [row({ kind: "note", id: "n1" })] }));
    expect(discard).not.toHaveBeenCalled();
  });
});

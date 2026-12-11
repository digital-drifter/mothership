import { beforeEach, describe, expect, test, vi } from "vitest";

vi.mock("../ipc", () => ({
  api: {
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
  },
}));
vi.mock("../dialogs", () => ({
  promptText: vi.fn(),
  editCommand: vi.fn(),
  customAgent: vi.fn(),
  confirmAction: vi.fn(),
  pickFolder: vi.fn(),
}));

import * as dialogs from "../dialogs";
import { api } from "../ipc";
import type { ProjectSection, Row } from "../ipc";
import { banner, selected } from "../state";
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
});

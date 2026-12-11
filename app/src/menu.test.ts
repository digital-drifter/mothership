import { beforeEach, describe, expect, test, vi } from "vitest";

vi.mock("./ipc", () => ({ api: { openSettings: vi.fn(), stopAllAndQuit: vi.fn() } }));
vi.mock("./dialogs", () => ({ confirmAction: vi.fn() }));
vi.mock("./notes/quit", () => ({ saveBeforeQuit: vi.fn() }));
vi.mock("./sidebar/actions", () => ({ addProject: vi.fn() }));
vi.mock("./sidebar/render", () => ({ revealProject: vi.fn() }));

import { confirmAction } from "./dialogs";
import { api } from "./ipc";
import type { ProjectSection, SidebarModel } from "./ipc";
import { handleMenu } from "./menu";
import { saveBeforeQuit } from "./notes/quit";
import { addProject } from "./sidebar/actions";
import { revealProject } from "./sidebar/render";
import { banner, selected, sidebar } from "./state";

function project(slug: string, ids: string[]): ProjectSection {
  return {
    slug,
    name: slug,
    path: `/${slug}`,
    folderMissing: false,
    agents: ids.map((id) => ({
      id,
      kind: "agent" as const,
      name: id,
      state: { state: "running" as const },
      busy: false,
      commandSlug: null,
    })),
    commands: [],
    terminals: [],
    notes: [],
  };
}

beforeEach(() => {
  vi.clearAllMocks();
  vi.mocked(saveBeforeQuit).mockResolvedValue(true);
  banner.value = null;
  selected.value = null;
  const model: SidebarModel = { projects: [project("a", ["a-1", "a-2"]), project("b", [])], other: [] };
  sidebar.value = model;
});

describe("handleMenu", () => {
  test("testAddProjectRunsTheSidebarAction", async () => {
    await handleMenu("add_project");
    expect(addProject).toHaveBeenCalledTimes(1);
  });

  test("testSettingsOpensTheSettingsWindow", async () => {
    await handleMenu("settings");
    expect(api.openSettings).toHaveBeenCalledTimes(1);
  });

  test("testStopAllSavesNotesBeforeStopping", async () => {
    const calls: string[] = [];
    vi.mocked(confirmAction).mockImplementation(async () => {
      calls.push("confirm");
      return true;
    });
    vi.mocked(saveBeforeQuit).mockImplementation(async () => {
      calls.push("save");
      return true;
    });
    vi.mocked(api.stopAllAndQuit).mockImplementation(async () => {
      calls.push("stop");
    });
    await handleMenu("stop_all");
    expect(calls).toEqual(["confirm", "save", "stop"]);
  });

  test("testStopAllIsCancelledWhenNotesCannotBeSaved", async () => {
    vi.mocked(confirmAction).mockResolvedValue(true);
    vi.mocked(saveBeforeQuit).mockResolvedValue(false);
    await handleMenu("stop_all");
    expect(api.stopAllAndQuit).not.toHaveBeenCalled();
  });

  test("testProjectSelectsItsFirstRowAndUnfolds", async () => {
    await handleMenu("project_1");
    expect(selected.value).toBe("a-1");
    expect(revealProject).toHaveBeenCalledWith("a");
  });

  test("testProjectWithoutRowsOnlyUnfolds", async () => {
    selected.value = "keep";
    await handleMenu("project_2");
    expect(selected.value).toBe("keep");
    expect(revealProject).toHaveBeenCalledWith("b");
  });

  test("testMissingProjectIsIgnored", async () => {
    await handleMenu("project_7");
    expect(revealProject).not.toHaveBeenCalled();
  });

  test("testStopAllAsksThenQuits", async () => {
    vi.mocked(confirmAction).mockResolvedValue(true);
    await handleMenu("stop_all");
    expect(confirmAction).toHaveBeenCalledWith(
      "Stop all sessions and quit?",
      "Every running agent, command and terminal will be ended.",
      "Stop All and Quit",
    );
    expect(api.stopAllAndQuit).toHaveBeenCalledTimes(1);
  });

  test("testStopAllDeclinedDoesNothing", async () => {
    vi.mocked(confirmAction).mockResolvedValue(false);
    await handleMenu("stop_all");
    expect(api.stopAllAndQuit).not.toHaveBeenCalled();
  });

  test("testFailuresGoToTheBanner", async () => {
    vi.mocked(confirmAction).mockResolvedValue(true);
    vi.mocked(api.stopAllAndQuit).mockRejectedValue("boom");
    await handleMenu("stop_all");
    expect(banner.value).toEqual({ kind: "error", text: "boom" });
  });
});

import { effect } from "@preact/signals-core";
import { beforeEach, describe, expect, test, vi } from "vitest";
import type { ProjectSection, Row, SidebarModel } from "./ipc";
import {
  allRows,
  followActiveProject,
  ownerOf,
  resolveActive,
  rowsOf,
  runningCommandCount,
  sectionOf,
  setActiveProject,
  shortenHome,
  tileLabel,
  tileLabels,
} from "./project";
import { activeProject, focusRow, OTHER, selected, sidebar } from "./state";

function row(id: string, over: Partial<Row> = {}): Row {
  return { id, kind: "agent", name: id, state: { state: "running" }, busy: false, commandSlug: null, ...over };
}

function project(slug: string, over: Partial<ProjectSection> = {}): ProjectSection {
  return {
    slug,
    name: slug,
    path: `/${slug}`,
    folderMissing: false,
    agents: [],
    commands: [],
    terminals: [],
    notes: [],
    ...over,
  };
}

function model(projects: ProjectSection[], other: Row[] = []): SidebarModel {
  return { projects, other };
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  activeProject.value = null;
  localStorage.clear();
});

describe("project helpers", () => {
  test("rowsOf lists agents, commands, terminals then notes", () => {
    const p = project("a", {
      agents: [row("g")],
      commands: [row("c", { kind: "command" })],
      terminals: [row("t", { kind: "terminal" })],
      notes: [row("n", { kind: "note" })],
    });
    expect(rowsOf(p).map((r) => r.id)).toEqual(["g", "c", "t", "n"]);
  });

  test("allRows lists every project's rows then the other sessions", () => {
    const m = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })], [row("x")]);
    expect(allRows(m).map((r) => r.id)).toEqual(["a1", "b1", "x"]);
  });

  test("sectionOf finds a project by slug, and is null for OTHER, unknown or no model", () => {
    const m = model([project("a")]);
    expect(sectionOf(m, "a")?.slug).toBe("a");
    expect(sectionOf(m, OTHER)).toBeNull();
    expect(sectionOf(m, "zzz")).toBeNull();
    expect(sectionOf(null, "a")).toBeNull();
    expect(sectionOf(m, null)).toBeNull();
  });

  test("resolveActive keeps a wanted project that exists", () => {
    expect(resolveActive(model([project("a"), project("b")]), "b")).toBe("b");
  });
  test("resolveActive falls back to the first project when the wanted one is gone", () => {
    expect(resolveActive(model([project("a")]), "zzz")).toBe("a");
  });
  test("resolveActive keeps OTHER only while there are other sessions", () => {
    expect(resolveActive(model([project("a")], [row("x")]), OTHER)).toBe(OTHER);
    expect(resolveActive(model([project("a")]), OTHER)).toBe("a");
  });
  test("resolveActive is null with no projects and no other sessions", () => {
    expect(resolveActive(model([]), "a")).toBeNull();
  });
  test("ownerOf finds the project of a row, OTHER, or null", () => {
    const m = model([project("a", { notes: [row("n1", { kind: "note" })] })], [row("x")]);
    expect(ownerOf(m, "n1")).toBe("a");
    expect(ownerOf(m, "x")).toBe(OTHER);
    expect(ownerOf(m, "nope")).toBeNull();
  });
  test("tileLabel is the first two letters, lower case", () => {
    expect(tileLabel("EventSprout")).toBe("ev");
    expect(tileLabel("  Mothership")).toBe("mo");
    expect(tileLabel("x")).toBe("x");
    expect(tileLabel("🛸 ship")).toBe("🛸s"); // code points, spaces skipped
    expect(tileLabel("   ")).toBe("?");
  });
  test("tileLabel uses the initials of a name with several words", () => {
    expect(tileLabel("old-site")).toBe("os");
    expect(tileLabel("my_big app")).toBe("mb");
  });
  test("tileLabels gives clashing projects different labels, in order", () => {
    expect(tileLabels(["mothership", "mobile", "motor", "es"])).toEqual(["mo", "mb", "mt", "es"]);
    expect(tileLabels(["a", "a"])).toEqual(["a", "a"]); // nothing else to try
  });
  test("shortenHome replaces the home folder with ~", () => {
    expect(shortenHome("/Users/b/code/es", "/Users/b")).toBe("~/code/es");
    expect(shortenHome("/Users/b", "/Users/b")).toBe("~");
    expect(shortenHome("/Users/bob/code", "/Users/b")).toBe("/Users/bob/code");
    expect(shortenHome("C:\\Users\\b\\es", "C:\\Users\\b")).toBe("~\\es");
    expect(shortenHome("/x", null)).toBe("/x");
  });
  test("runningCommandCount counts running commands only", () => {
    const p = project("a", {
      agents: [row("g")],
      commands: [row("c1", { kind: "command" }), row("c2", { kind: "command", state: { state: "notStarted" } })],
    });
    expect(runningCommandCount(p)).toBe(1);
  });
});

describe("followActiveProject", () => {
  test("at start the stored project is used, else the first", () => {
    localStorage.setItem("activeProject", "b");
    sidebar.value = model([project("a"), project("b")]);
    const stop = followActiveProject();
    expect(activeProject.value).toBe("b");
    stop();
  });
  test("with nothing stored the first project is used", () => {
    sidebar.value = model([project("a"), project("b")]);
    const stop = followActiveProject();
    expect(activeProject.value).toBe("a");
    stop();
  });
  test("a stored project that no longer exists falls back to the first", () => {
    localStorage.setItem("activeProject", "gone");
    sidebar.value = model([project("a")]);
    const stop = followActiveProject();
    expect(activeProject.value).toBe("a");
    stop();
  });
  test("a throwing localStorage does not break startup", () => {
    const spy = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    sidebar.value = model([project("a")]);
    const stop = followActiveProject();
    expect(activeProject.value).toBe("a");
    stop();
    spy.mockRestore();
  });
  test("setActiveProject stores the choice", () => {
    sidebar.value = model([project("a"), project("b")]);
    const stop = followActiveProject();
    setActiveProject("b");
    expect(localStorage.getItem("activeProject")).toBe("b");
    stop();
  });
  test("setActiveProject selects the row last selected there, else the first row, else nothing", () => {
    sidebar.value = model([
      project("a", { agents: [row("a1"), row("a2")] }),
      project("b", { agents: [row("b1")] }),
      project("c"),
    ]);
    const stop = followActiveProject();
    selected.value = "a2";
    setActiveProject("b");
    expect(selected.value).toBe("b1");
    setActiveProject("a");
    expect(selected.value).toBe("a2");
    setActiveProject("c");
    expect(selected.value).toBeNull();
    stop();
  });
  test("setActiveProject never shows the new project with the old selection", () => {
    sidebar.value = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    const stop = followActiveProject();
    selected.value = "a1";
    const seen: string[] = [];
    const stopWatch = effect(() => {
      seen.push(`${activeProject.value}:${selected.value}`);
    });
    seen.length = 0;
    setActiveProject("b");
    expect(seen).toEqual(["b:b1"]);
    stopWatch();
    stop();
  });
  test("setActiveProject to OTHER selects the first other session", () => {
    sidebar.value = model([project("a")], [row("x"), row("y")]);
    const stop = followActiveProject();
    setActiveProject(OTHER);
    expect(selected.value).toBe("x");
    stop();
  });
  test("selecting a row in another project makes that project active", () => {
    sidebar.value = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    const stop = followActiveProject();
    selected.value = "b1";
    expect(activeProject.value).toBe("b");
    expect(localStorage.getItem("activeProject")).toBe("b");
    stop();
  });
  test("removing the active project activates the first and selects its row", () => {
    sidebar.value = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    const stop = followActiveProject();
    setActiveProject("b");
    sidebar.value = model([project("a", { agents: [row("a1")] })]);
    expect(activeProject.value).toBe("a");
    expect(selected.value).toBe("a1");
    stop();
  });
  test("the last selection is restored once it is listed, which can be after the first model", () => {
    localStorage.setItem("activeProject", "b");
    localStorage.setItem("lastRows", JSON.stringify({ b: "b-agent" }));
    const stop = followActiveProject();
    sidebar.value = model([project("a"), project("b", { commands: [row("b-cmd", { kind: "command" })] })]);
    expect(selected.value).toBeNull();
    sidebar.value = model([project("a"), project("b", { agents: [row("b-agent")] })]);
    expect(selected.value).toBe("b-agent");
    expect(focusRow.value).toBe("b-agent");
    stop();
  });

  test("a selection made before the restore wins", () => {
    localStorage.setItem("lastRows", JSON.stringify({ a: "a-agent" }));
    const stop = followActiveProject();
    sidebar.value = model([project("a", { commands: [row("a-cmd", { kind: "command" })] })]);
    selected.value = "a-cmd";
    sidebar.value = model([project("a", { agents: [row("a-agent")], commands: [row("a-cmd", { kind: "command" })] })]);
    expect(selected.value).toBe("a-cmd");
    stop();
  });

  test("a row selected before it is listed is still remembered for its project", () => {
    const stop = followActiveProject();
    sidebar.value = model([project("a", { agents: [row("a1")] }), project("b")]);
    selected.value = "a2";
    sidebar.value = model([project("a", { agents: [row("a1"), row("a2")] }), project("b")]);
    setActiveProject("b");
    setActiveProject("a");
    expect(selected.value).toBe("a2");
    stop();
  });

  test("stopping ends the following", () => {
    sidebar.value = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    const stop = followActiveProject();
    stop();
    selected.value = "b1";
    expect(activeProject.value).toBe("a");
  });
});

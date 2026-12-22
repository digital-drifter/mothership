import { beforeEach, describe, expect, test, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  startCommand: vi.fn(async () => undefined),
  stopSession: vi.fn(async (_row: { id: string }): Promise<void> => undefined),
}));
vi.mock("../sidebar/actions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../sidebar/actions")>()),
  startCommand: mocks.startCommand,
  stopSession: mocks.stopSession,
}));

import type { ProjectSection, Row, SidebarModel } from "../ipc";
import { activeProject, deckOpen, OTHER, selected, sidebar } from "../state";
import { buildEntries, filterEntries, type PaletteEntry } from "./entries";

function row(id: string, over: Partial<Row> = {}): Row {
  return { id, kind: "agent", name: id, state: { state: "running" }, busy: false, commandSlug: null, ...over };
}

function cmd(id: string, over: Partial<Row> = {}): Row {
  return row(id, { kind: "command", commandSlug: id, ...over });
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

const openAgentMenu = vi.fn(async (_section: ProjectSection) => undefined);
const focusDetail = vi.fn((): void => undefined);

/** Builds the entries the palette would show, with `m` as the current model. */
function build(m: SidebarModel, active: string | null): PaletteEntry[] {
  sidebar.value = m;
  return buildEntries(m, active, { openAgentMenu, focusDetail });
}

function texts(entries: PaletteEntry[], section: PaletteEntry["section"]): string[] {
  return entries.filter((e) => e.section === section).map((e) => `${e.verb} ${e.label}`.trim());
}

function entry(entries: PaletteEntry[], id: string): PaletteEntry {
  const found = entries.find((e) => e.id === id);
  if (!found) throw new Error(`no entry ${id}`);
  return found;
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  mocks.startCommand.mockClear();
  mocks.stopSession.mockClear();
  openAgentMenu.mockClear();
  focusDetail.mockClear();
});

describe("palette entries", () => {
  test("commands get Run when not running, Stop and Restart when running", () => {
    const e = build(
      model([
        project("a", {
          commands: [cmd("c1", { name: "Admin" }), cmd("c2", { name: "Box", state: { state: "notStarted" } })],
        }),
      ]),
      "a",
    );
    expect(texts(e, "Actions").slice(0, 4)).toEqual(["Stop Admin", "Restart Admin", "Run Box", "Stop all commands"]);
  });

  test("the fixed actions follow in order", () => {
    expect(texts(build(model([project("a")]), "a"), "Actions")).toEqual([
      "New terminal",
      "New command…",
      "New note…",
      "New agent…",
      "Show Processes",
      "Rename project…",
      "Add project…",
      "Settings…",
    ]);
  });

  test("a missing folder leaves out Run, Restart and the New entries except note", () => {
    const e = build(
      model([
        project("a", { folderMissing: true, commands: [cmd("c1"), cmd("c2", { state: { state: "notStarted" } })] }),
      ]),
      "a",
    );
    expect(texts(e, "Actions")).toEqual([
      "Stop c1",
      "Stop all commands",
      "New note…",
      "Show Processes",
      "Rename project…",
      "Add project…",
      "Settings…",
    ]);
  });

  test("with OTHER or no project only Add project and Settings are offered", () => {
    expect(texts(build(model([], [row("x")]), OTHER), "Actions")).toEqual(["Add project…", "Settings…"]);
    expect(texts(build(model([]), null), "Actions")).toEqual(["Add project…", "Settings…"]);
    expect(texts(buildEntries(null, null, { openAgentMenu, focusDetail }), "Actions")).toEqual([
      "Add project…",
      "Settings…",
    ]);
  });

  test("the selected row's own actions follow the project's", () => {
    const m = model([
      project("a", {
        agents: [row("g")],
        commands: [cmd("c")],
        terminals: [row("t", { kind: "terminal" })],
        notes: [row("n", { kind: "note" })],
      }),
    ]);
    const offered = (id: string): string[] => {
      selected.value = id;
      const all = texts(build(m, "a"), "Actions");
      return all.slice(all.indexOf("Rename project…") + 1, all.indexOf("Add project…"));
    };
    expect(offered("g")).toEqual(["Find in terminal…", "Rename g", "Restart g", "Close g"]);
    expect(offered("t")).toEqual(["Find in terminal…", "Rename t", "Restart t", "Close t"]);
    expect(offered("c")).toEqual(["Find in terminal…", "Edit c", "Delete c"]);
    expect(offered("n")).toEqual(["Rename n", "Delete n"]);
  });

  test("Show Processes toggles the slideout", async () => {
    deckOpen.value = false;
    await entry(build(model([project("a")]), "a"), "processes").run();
    expect(deckOpen.value).toBe(true);
    expect(texts(build(model([project("a")]), "a"), "Actions")).toContain("Hide Processes");
    deckOpen.value = false;
  });

  test("a project entry shows that project, even one without rows", async () => {
    const e = build(model([project("a", { terminals: [row("t1")] }), project("b")]), "a");
    await entry(e, "project:b").run();
    expect(activeProject.value).toBe("b");
  });

  test("Go to lists every project, then every row and the other sessions", () => {
    const e = build(
      model(
        [
          project("a", { name: "Alpha", agents: [row("a1")], notes: [row("n", { kind: "note" })] }),
          project("b", { name: "Beta", terminals: [row("b1")] }),
        ],
        [row("x")],
      ),
      "a",
    );
    expect(e.filter((x) => x.section === "Go to").map((x) => [x.label, x.hint])).toEqual([
      ["Alpha", "project"],
      ["Beta", "project"],
      ["a1", "Alpha"],
      ["n", "Alpha"],
      ["b1", "Beta"],
      ["x", "other"],
    ]);
    expect(entry(e, "go:a1").row?.id).toBe("a1");
    expect(entry(e, "go:a1").verb).toBe("");
  });

  test("a Go to entry selects its row", async () => {
    const e = build(model([project("a", { terminals: [row("t1")] }), project("b", { terminals: [row("t2")] })]), "a");
    await entry(e, "go:t2").run();
    expect(selected.value).toBe("t2");
  });

  test("a Go to entry focuses the detail after selecting its row", async () => {
    const e = build(model([project("a", { terminals: [row("t1")] })]), "a");
    focusDetail.mockImplementation(() => expect(selected.value).toBe("t1"));
    await entry(e, "go:t1").run();
    expect(focusDetail).toHaveBeenCalledTimes(1);
  });

  test("a Go to entry whose row is gone does nothing", async () => {
    const e = build(model([project("a", { terminals: [row("t1")] })]), "a");
    sidebar.value = model([project("a")]);
    await entry(e, "go:t1").run();
    expect(selected.value).toBeNull();
    expect(focusDetail).not.toHaveBeenCalled();
  });

  test("ids are unique even when names repeat", () => {
    const e = build(
      model([
        project("a", {
          commands: [
            cmd("c1", { name: "dev" }),
            cmd("c2", { name: "dev" }),
            cmd("c3", { name: "dev", state: { state: "notStarted" } }),
          ],
        }),
      ]),
      "a",
    );
    const ids = e.map((x) => x.id);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toEqual(
      expect.arrayContaining(["stop:c1", "stop:c2", "restart:c1", "restart:c2", "run:c3", "go:c1", "go:c2"]),
    );
  });

  test("Run and Stop look the command up again and skip it when gone", async () => {
    const before = model([project("a", { commands: [cmd("c1"), cmd("c2", { state: { state: "notStarted" } })] })]);
    const e = build(before, "a");
    await entry(e, "run:c2").run();
    expect(mocks.startCommand).toHaveBeenCalledWith(before.projects[0], before.projects[0]!.commands[1]);
    sidebar.value = model([project("a")]);
    await entry(e, "stop:c1").run();
    await entry(e, "run:c2").run();
    expect(mocks.stopSession).not.toHaveBeenCalled();
    expect(mocks.startCommand).toHaveBeenCalledTimes(1);
  });

  test("Stop all commands stops each command running now", async () => {
    const e = build(model([project("a", { commands: [cmd("c1"), cmd("c2")] })]), "a");
    sidebar.value = model([
      project("a", { commands: [cmd("c1"), cmd("c2", { state: { state: "exited", code: 0 } }), cmd("c3")] }),
    ]);
    await entry(e, "stop-all").run();
    expect(mocks.stopSession.mock.calls.map(([r]) => r.id)).toEqual(["c1", "c3"]);
  });

  test("New agent opens the agent menu for the project", async () => {
    const e = build(model([project("a")]), "a");
    await entry(e, "new-agent").run();
    expect(openAgentMenu).toHaveBeenCalledWith(expect.objectContaining({ slug: "a" }));
    sidebar.value = model([]);
    await entry(e, "new-agent").run();
    expect(openAgentMenu).toHaveBeenCalledTimes(1);
  });

  test("filterEntries matches verb and label, ignoring case, as plain text", () => {
    const e = build(model([project("a", { commands: [cmd("c1", { name: "Dev (admin)" })] })]), "a");
    expect(filterEntries(e, "stop dev").map((x) => x.id)).toEqual(["stop:c1"]);
    expect(filterEntries(e, "(ADMIN)").map((x) => x.id)).toEqual(["stop:c1", "restart:c1", "go:c1"]);
    expect(filterEntries(e, ".*")).toEqual([]);
    expect(filterEntries(e, "   ")).toEqual(e);
  });
});

import { beforeEach, describe, expect, test, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  popup: vi.fn(async (_entries: unknown, _onPick: (id: string) => void, _at?: unknown): Promise<void> => undefined),
  homeDir: vi.fn(async (): Promise<string> => "/home/nobody"),
  addProject: vi.fn(async () => undefined),
  makeSortable: vi.fn<typeof import("./drag").makeSortable>(),
}));
vi.mock("./menus", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./menus")>()),
  popup: mocks.popup,
}));
vi.mock("@tauri-apps/api/path", () => ({ homeDir: mocks.homeDir }));
vi.mock("./actions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./actions")>()),
  addProject: mocks.addProject,
}));
vi.mock("./drag", async (importOriginal) => {
  const original = await importOriginal<typeof import("./drag")>();
  mocks.makeSortable.mockImplementation(original.makeSortable);
  return { ...original, makeSortable: mocks.makeSortable };
});

import type { ProjectSection, Row, SidebarModel } from "../ipc";
import { activeProject, OTHER, selected, sidebar } from "../state";
import { applyOverride } from "./drag";
import { sessionMenu } from "./menus";
import { mountSidebar, reconcileRows, rowSignature, runningSessionCount } from "./render";

function row(id: string, over: Partial<Row> = {}): Row {
  return {
    id,
    kind: "agent",
    name: id,
    state: { state: "running" },
    busy: false,
    commandSlug: null,
    ...over,
  };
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

function make(r: Row): HTMLElement {
  const el = document.createElement("li");
  el.dataset.id = r.id;
  return el;
}

function childIds(list: HTMLElement): string[] {
  return Array.from(list.children).map((c) => (c as HTMLElement).dataset.id ?? "");
}

let root: HTMLElement;

function mount(projects: ProjectSection[], other: Row[] = [], mac = false): void {
  sidebar.value = model(projects, other);
  mountSidebar(root, mac);
}

/** The `data-id`s of the elements under the sidebar that match `selector`, in order. */
function ids(selector: string): string[] {
  return Array.from(root.querySelectorAll<HTMLElement>(selector)).map((e) => e.dataset.id ?? "");
}

async function flush(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0));
}

beforeEach(() => {
  sidebar.value = null;
  activeProject.value = null;
  selected.value = null;
  localStorage.clear();
  mocks.popup.mockClear();
  mocks.addProject.mockClear();
  mocks.homeDir.mockReset();
  mocks.homeDir.mockResolvedValue("/home/nobody");
  root = document.createElement("div");
  document.body.replaceChildren(root);
});

describe("reconcileRows", () => {
  test("reconcileRows reuses elements and only updates changed rows", () => {
    const list = document.createElement("ul");
    const update = vi.fn((el: HTMLElement, r: Row) => {
      el.textContent = `${r.name}:${r.busy}`;
    });
    const rows = [row("a"), row("b"), row("c")];
    reconcileRows(list, rows, make, update);
    const before = Array.from(list.children);
    update.mockClear();

    reconcileRows(list, [row("a"), row("b", { busy: true }), row("c")], make, update);

    expect(Array.from(list.children)).toEqual(before);
    expect(update).toHaveBeenCalledTimes(1);
    expect(update.mock.calls[0]?.[1].id).toBe("b");
    expect(childIds(list)).toEqual(["a", "b", "c"]);
  });

  test("reconcileRows reorders and removes", () => {
    const list = document.createElement("ul");
    const update = vi.fn();
    reconcileRows(list, [row("a"), row("b"), row("c")], make, update);
    const c = list.children[2];

    reconcileRows(list, [row("c"), row("a")], make, update);

    expect(childIds(list)).toEqual(["c", "a"]);
    expect(list.children[0]).toBe(c);
  });

  test("reconcileRows adds new rows in position", () => {
    const list = document.createElement("ul");
    reconcileRows(list, [row("a"), row("c")], make, vi.fn());
    reconcileRows(list, [row("a"), row("b"), row("c")], make, vi.fn());
    expect(childIds(list)).toEqual(["a", "b", "c"]);
  });

  test("reconcileRows does no DOM writes when nothing changed", async () => {
    const list = document.createElement("ul");
    const rows = [row("a"), row("b")];
    reconcileRows(list, rows, make, vi.fn());
    const observer = new MutationObserver(() => undefined);
    observer.observe(list, { subtree: true, childList: true, attributes: true, characterData: true });
    reconcileRows(
      list,
      rows.map((r) => ({ ...r })),
      make,
      vi.fn(),
    );
    await Promise.resolve();
    expect(observer.takeRecords()).toHaveLength(0);
    observer.disconnect();
  });

  test("rowSignature differs when any field differs", () => {
    expect(rowSignature(row("a"))).toBe(rowSignature(row("a")));
    expect(rowSignature(row("a"))).not.toBe(rowSignature(row("a", { busy: true })));
  });
});

describe("runningSessionCount", () => {
  function section(): ProjectSection {
    return project("p", {
      agents: [row("a1"), row("a2", { state: { state: "exited", code: 1 } })],
      commands: [row("c1", { kind: "command", state: { state: "notStarted" } })],
      terminals: [row("t1", { kind: "terminal" })],
    });
  }

  test("runningSessionCount counts only running rows", () => {
    expect(runningSessionCount(section())).toBe(2);
  });

  test("runningSessionCount is zero when nothing runs", () => {
    const s = section();
    s.agents = [];
    s.terminals = [];
    expect(runningSessionCount(s)).toBe(0);
  });
});

describe("applyOverride", () => {
  const rows = [row("a"), row("b"), row("c")];
  test("keeps the dropped order until the model matches it", () => {
    const held = applyOverride(rows, ["c", "a", "b"]);
    expect(held.rows.map((r) => r.id)).toEqual(["c", "a", "b"]);
    expect(held.settled).toBe(false);
    const caught = applyOverride([row("c"), row("a"), row("b")], ["c", "a", "b"]);
    expect(caught.settled).toBe(true);
  });
  test("without an override the model order stands", () => {
    expect(applyOverride(rows, undefined)).toEqual({ rows, settled: true });
  });
  test("applyOverride drops the override when the row set differs", () => {
    const result = applyOverride([row("a"), row("b")], ["b", "a", "c"]);
    expect(result).toMatchObject({ settled: true });
    expect(result.rows.map((r) => r.id)).toEqual(["a", "b"]);
  });
});

describe("sidebar for one project", () => {
  test("the sidebar shows only the active project", () => {
    mount([project("a", { name: "Alpha", agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    activeProject.value = "a";
    expect(root.querySelector(".side-name")?.textContent).toBe("Alpha");
    expect(ids(".row-item")).toEqual(["a1"]);
    activeProject.value = "b";
    expect(ids(".row-item")).toEqual(["b1"]);
  });

  test("before a project is active the first one is shown", () => {
    mount([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    expect(root.querySelector(".side-name")?.textContent).toBe("a");
    expect(ids(".row-item")).toEqual(["a1"]);
  });

  test("the header shows the folder with the home folder shortened", async () => {
    mocks.homeDir.mockResolvedValue("/Users/b");
    mount([project("a", { path: "/Users/b/code/a" })]);
    await flush();
    expect(root.querySelector(".side-path")?.textContent).toBe("~/code/a");
    expect(root.querySelector(".side-path")?.getAttribute("title")).toBe("/Users/b/code/a");
  });

  test("on macOS the sidebar head is a window drag region", () => {
    mount([project("a")], [], true);
    for (const selector of [".side-head", ".side-name", ".side-path"]) {
      expect(root.querySelector(selector)?.hasAttribute("data-tauri-drag-region")).toBe(true);
    }
  });

  test("elsewhere the sidebar head is not a window drag region", () => {
    mount([project("a")], [], false);
    expect(root.querySelector(".side-head")).not.toBeNull();
    expect(root.querySelector("[data-tauri-drag-region]")).toBeNull();
  });

  test("the header shows the full path when the home folder is unknown", async () => {
    mocks.homeDir.mockRejectedValue(new Error("no home"));
    mount([project("a", { path: "/Users/b/code/a" })]);
    await flush();
    expect(root.querySelector(".side-path")?.textContent).toBe("/Users/b/code/a");
  });

  test("a missing folder replaces the path with a warning", () => {
    mount([project("a", { folderMissing: true })]);
    expect(root.querySelector(".side-path")?.textContent).toBe("Folder missing");
    expect(root.querySelector(".side-path")?.classList.contains("side-warning")).toBe(true);
  });

  test("all four groups show their title and + even when empty", () => {
    mount([project("a")]);
    expect(Array.from(root.querySelectorAll(".group-title")).map((t) => t.textContent)).toEqual([
      "Agents",
      "Commands",
      "Terminals",
      "Notes",
    ]);
    expect(root.querySelectorAll(".group-add")).toHaveLength(4);
  });

  test("OTHER shows the other sessions with no + buttons", () => {
    mount([project("a")], [row("x")]);
    activeProject.value = OTHER;
    expect(root.querySelector(".side-name")?.textContent).toBe("Other sessions");
    expect(ids(".row-item")).toEqual(["x"]);
    expect(root.querySelectorAll(".group-add")).toHaveLength(0);
  });

  test("with no projects the sidebar offers Add Project", () => {
    mount([]);
    expect(root.querySelector(".sidebar-empty")?.textContent).toContain("No projects yet");
    root.querySelector<HTMLButtonElement>(".add-project")?.click();
    expect(mocks.addProject).toHaveBeenCalled();
  });

  test("the empty state goes away once there is a project", () => {
    mount([]);
    sidebar.value = model([project("a")]);
    expect(root.querySelector<HTMLElement>(".sidebar-empty")?.hidden).toBe(true);
    expect(root.querySelector<HTMLElement>(".side-head")?.hidden).toBe(false);
  });

  test("switching away and back keeps a group's drag order override", () => {
    mount([project("a", { agents: [row("a1"), row("a2")] }), project("b", { agents: [row("b1")] })]);
    activeProject.value = "a";
    const call = mocks.makeSortable.mock.calls.find(
      ([list, slug, kind]) => root.contains(list) && slug === "a" && kind === "agent",
    );
    const dropped = call?.[3];
    expect(dropped).toBeDefined();
    dropped?.(["a2", "a1"]);
    activeProject.value = "b";
    // The model moves on while a is hidden, still in the old order.
    sidebar.value = model([
      project("a", { agents: [row("a1", { busy: true }), row("a2")] }),
      project("b", { agents: [row("b1")] }),
    ]);
    activeProject.value = "a";
    expect(ids(".row-item")).toEqual(["a2", "a1"]);
  });

  test("switching the active project does not rebuild a section that exists", () => {
    mount([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    activeProject.value = "a";
    const section = root.querySelector('.project[data-id="a"]');
    const rowEl = root.querySelector('[data-id="a1"]');
    activeProject.value = "b";
    expect(root.querySelector('.project[data-id="a"]')).toBeNull();
    activeProject.value = "a";
    expect(root.querySelector('.project[data-id="a"]')).toBe(section);
    expect(root.querySelector('[data-id="a1"]')).toBe(rowEl);
  });

  test("switching the project with the focus in the tree focuses the new project's selected row", () => {
    mount([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1"), row("b2")] })]);
    activeProject.value = "a";
    root.querySelector<HTMLElement>('[data-id="a1"] .row')!.focus();
    selected.value = "b2";
    activeProject.value = "b";
    expect(document.activeElement).toBe(root.querySelector('[data-id="b2"] .row'));
  });

  test("switching the project with the focus in the tree and nothing selected there focuses its first item", () => {
    mount([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1"), row("b2")] })]);
    activeProject.value = "a";
    root.querySelector<HTMLElement>('[data-id="a1"] .row')!.focus();
    selected.value = "a1";
    activeProject.value = "b";
    expect(document.activeElement).toBe(root.querySelector('[data-id="b1"] .row'));
  });

  test("switching to a project with no rows keeps the focus in the sidebar", () => {
    mount([project("a", { agents: [row("a1")] }), project("b")]);
    activeProject.value = "a";
    root.querySelector<HTMLElement>('[data-id="a1"] .row')!.focus();
    activeProject.value = "b";
    expect(document.activeElement).not.toBe(document.body);
    expect(root.contains(document.activeElement)).toBe(true);
  });

  test("switching the project with the focus outside the tree leaves the focus alone", () => {
    mount([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    activeProject.value = "a";
    const elsewhere = document.createElement("button");
    document.body.append(elsewhere);
    elsewhere.focus();
    activeProject.value = "b";
    expect(document.activeElement).toBe(elsewhere);
  });

  test("a removed project's section is dropped", () => {
    mount([project("a"), project("b")]);
    activeProject.value = "a";
    const section = root.querySelector('.project[data-id="a"]');
    sidebar.value = model([project("b")]);
    sidebar.value = model([project("a"), project("b")]);
    activeProject.value = "a";
    expect(root.querySelector('.project[data-id="a"]')).not.toBe(section);
  });

  test("an unchanged model writes nothing", async () => {
    const projects = [
      project("a", {
        agents: [row("a1", { busy: true })],
        commands: [row("a-cmd", { kind: "command", state: { state: "exited", code: 1 }, commandSlug: "dev" })],
        notes: [row("a-note", { kind: "note", state: { state: "notStarted" } })],
      }),
      project("b"),
    ];
    mount(projects, [row("x")]);
    await flush();
    const observer = new MutationObserver(() => undefined);
    observer.observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
    sidebar.value = structuredClone(model(projects, [row("x")]));
    activeProject.value = "a";
    await Promise.resolve();
    expect(observer.takeRecords()).toHaveLength(0);
    observer.disconnect();
  });

  test("renders groups and rows and selects on click", () => {
    const cmd = row("p-cmd-dev", {
      kind: "command",
      name: "<b>dev</b>",
      state: { state: "notStarted" },
      commandSlug: "dev",
    });
    mount([project("p", { name: "Proj", agents: [row("p-agent-1", { busy: true })], commands: [cmd] })]);
    expect(root.querySelector('[role="tree"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="New agent"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="New command"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="New terminal"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="Start <b>dev</b>"]')).not.toBeNull();
    const spinner = root.querySelector('[data-id="p-agent-1"] .status');
    expect(spinner?.classList.contains("spinner")).toBe(true);
    expect(spinner?.getAttribute("role")).toBe("img");
    expect(spinner?.getAttribute("aria-label")).toBe("Working");
    // Names are text, never markup.
    expect(root.querySelector(".row-name b")).toBeNull();

    root.querySelector<HTMLElement>('[data-id="p-agent-1"] .row')?.click();
    expect(selected.value).toBe("p-agent-1");
    expect(root.querySelector('[data-id="p-agent-1"] .row')?.getAttribute("aria-selected")).toBe("true");
  });

  test("exited agents and commands show their exit only on the status mark, terminals also as text", () => {
    const state = { state: "exited", code: 2 } as const;
    mount([
      project("p", {
        agents: [row("p-a", { state })],
        commands: [row("p-c", { kind: "command", state, commandSlug: "dev" })],
        terminals: [row("p-t", { kind: "terminal", state })],
      }),
    ]);
    const detail = (id: string): string | null | undefined =>
      root.querySelector(`[data-id="${id}"] .row-detail`)?.textContent;
    expect(detail("p-a")).toBe("");
    expect(detail("p-c")).toBe("");
    expect(detail("p-t")).toBe("Exited (code 2)");
    for (const id of ["p-a", "p-c", "p-t"]) {
      expect(root.querySelector(`[data-id="${id}"] .status`)?.getAttribute("aria-label")).toBe("Exited (code 2)");
    }
  });

  test("selected is cleared when its row disappears", () => {
    mount([project("q", { agents: [row("q-agent-1")] })]);
    selected.value = "q-agent-1";
    sidebar.value = model([project("q")]);
    expect(selected.value).toBeNull();
  });

  test("a missing folder disables start and add buttons but not stop", () => {
    const notStarted = row("q-cmd-dev", { kind: "command", state: { state: "notStarted" }, commandSlug: "dev" });
    mount([project("q", { folderMissing: true, commands: [notStarted] })]);
    expect(root.querySelector<HTMLButtonElement>(".row-action")?.disabled).toBe(true);
    for (const b of root.querySelectorAll<HTMLButtonElement>(".group-add:not([data-kind='note'])")) {
      expect(b.disabled).toBe(true);
    }
    sidebar.value = model([
      project("q", { folderMissing: true, commands: [row("q-cmd-dev", { kind: "command", commandSlug: "dev" })] }),
    ]);
    expect(root.querySelector<HTMLButtonElement>(".row-action")?.disabled).toBe(false);
  });

  test("orphan command rows get no play/stop button", () => {
    mount([], [row("o-1", { kind: "command", commandSlug: "x" })]);
    activeProject.value = OTHER;
    expect(ids(".other-sessions .row-item")).toEqual(["o-1"]);
    expect(root.querySelector(".other-sessions .row-action")).toBeNull();
  });

  test("changing a project's rows does not rewrite its unchanged name", () => {
    mount([project("r", { agents: [row("r-1")] })]);
    const name = root.querySelector(".side-name");
    const observer = new MutationObserver(() => undefined);
    observer.observe(name as Node, { childList: true, characterData: true, subtree: true });
    sidebar.value = model([project("r")]);
    expect(observer.takeRecords()).toHaveLength(0);
  });
});

describe("notes group", () => {
  function setup(over: Partial<ProjectSection> = {}): void {
    mount([
      project("n", {
        notes: [row("ms-n-note-1", { kind: "note", name: "Ideas", state: { state: "notStarted" } })],
        ...over,
      }),
    ]);
  }

  test("a Notes group follows Terminals and its rows have no status or action", () => {
    setup();
    const titles = [...root.querySelectorAll(".project .group-title")].map((t) => t.textContent);
    expect(titles).toEqual(["Agents", "Commands", "Terminals", "Notes"]);
    const li = root.querySelector('[data-id="ms-n-note-1"]') as HTMLElement;
    expect(li.querySelector(".row-name")?.textContent).toBe("Ideas");
    expect(li.querySelector(".status")).toBeNull();
    expect(li.querySelector(".row-action")).toBeNull();
    expect(root.querySelector('button[aria-label="New note"]')).not.toBeNull();
  });

  test("the Notes add button stays enabled when the folder is missing", () => {
    setup({ folderMissing: true });
    expect(root.querySelector<HTMLButtonElement>('.group-add[data-kind="note"]')?.disabled).toBe(false);
    expect(root.querySelector<HTMLButtonElement>('.group-add[data-kind="agent"]')?.disabled).toBe(true);
  });

  test("a note with unsaved text is marked", async () => {
    setup();
    const { edit, resetDrafts } = await import("../notes/drafts");
    const main = root.querySelector('[data-id="ms-n-note-1"] .row') as HTMLElement;
    expect(main.classList.contains("row-unsaved")).toBe(false);
    edit({ id: "ms-n-note-1", project: "n", name: "Ideas" }, "x");
    expect(main.classList.contains("row-unsaved")).toBe(true);
    expect(main.getAttribute("aria-label")).toBe("Ideas, unsaved");
    resetDrafts();
    expect(main.classList.contains("row-unsaved")).toBe(false);
    expect(main.hasAttribute("aria-label")).toBe(false);
  });

  test("a note saved while its project is hidden is unmarked when shown again", async () => {
    mount([
      project("n", { notes: [row("ms-n-note-1", { kind: "note", name: "Ideas", state: { state: "notStarted" } })] }),
      project("m"),
    ]);
    activeProject.value = "n";
    const { edit, resetDrafts } = await import("../notes/drafts");
    edit({ id: "ms-n-note-1", project: "n", name: "Ideas" }, "x");
    activeProject.value = "m";
    resetDrafts();
    activeProject.value = "n";
    const main = root.querySelector('[data-id="ms-n-note-1"] .row') as HTMLElement;
    expect(main.classList.contains("row-unsaved")).toBe(false);
    expect(main.hasAttribute("aria-label")).toBe(false);
  });
});

describe("row context menus", () => {
  function setup(): void {
    mount([project("k", { agents: [row("k-agent-1"), row("k-agent-2")] })]);
  }

  test("Shift+F10 opens one menu and a following contextmenu within 500 ms is ignored", () => {
    setup();
    const item = root.querySelector<HTMLElement>('[data-id="k-agent-1"] .row') as HTMLElement;
    item.dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true, cancelable: true }));
    item.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    expect(mocks.popup).toHaveBeenCalledTimes(1);
  });

  test("a right click opens a menu", () => {
    setup();
    const item = root.querySelector<HTMLElement>('[data-id="k-agent-2"] .row') as HTMLElement;
    item.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
    expect(mocks.popup).toHaveBeenCalledTimes(1);
  });

  test("a right click on another session opens the session menu for an orphan", () => {
    const orphan = row("o-1", { kind: "terminal" });
    mount([], [orphan]);
    activeProject.value = OTHER;
    const item = root.querySelector<HTMLElement>('[data-id="o-1"] .row') as HTMLElement;
    item.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
    expect(mocks.popup).toHaveBeenCalledTimes(1);
    expect(mocks.popup.mock.calls[0]?.[0]).toEqual(sessionMenu(orphan, { folderMissing: false, orphan: true }));
  });
});

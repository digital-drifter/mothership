import { describe, expect, test, vi } from "vitest";

const popupSpy = vi.hoisted(() => vi.fn(async () => undefined));
vi.mock("./menus", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./menus")>()),
  popup: popupSpy,
}));
import type { ProjectSection, Row } from "../ipc";
import { applyOverride } from "./drag";
import { reconcileRows, rowSignature, runningSessionCount } from "./render";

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

function make(r: Row): HTMLElement {
  const el = document.createElement("li");
  el.dataset.id = r.id;
  return el;
}

function ids(list: HTMLElement): string[] {
  return Array.from(list.children).map((c) => (c as HTMLElement).dataset.id ?? "");
}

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
    expect(ids(list)).toEqual(["a", "b", "c"]);
  });

  test("reconcileRows reorders and removes", () => {
    const list = document.createElement("ul");
    const update = vi.fn();
    reconcileRows(list, [row("a"), row("b"), row("c")], make, update);
    const c = list.children[2];

    reconcileRows(list, [row("c"), row("a")], make, update);

    expect(ids(list)).toEqual(["c", "a"]);
    expect(list.children[0]).toBe(c);
  });

  test("reconcileRows adds new rows in position", () => {
    const list = document.createElement("ul");
    reconcileRows(list, [row("a"), row("c")], make, vi.fn());
    reconcileRows(list, [row("a"), row("b"), row("c")], make, vi.fn());
    expect(ids(list)).toEqual(["a", "b", "c"]);
  });

  test("reconcileRows does no DOM writes when nothing changed", async () => {
    const list = document.createElement("ul");
    const rows = [row("a"), row("b")];
    reconcileRows(list, rows, make, vi.fn());
    const observer = new MutationObserver(() => undefined);
    observer.observe(list, { subtree: true, childList: true, attributes: true, characterData: true });
    reconcileRows(list, rows.map((r) => ({ ...r })), make, vi.fn());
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
    return {
      slug: "p",
      name: "P",
      path: "/p",
      folderMissing: false,
      agents: [row("a1"), row("a2", { state: { state: "exited", code: 1 } })],
      commands: [row("c1", { kind: "command", state: { state: "notStarted" } })],
      terminals: [row("t1", { kind: "terminal" })],
      notes: [],
    };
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

describe("mountSidebar", () => {
  test("renders projects, groups and rows, selects on click, remembers folding", async () => {
    const { mountSidebar } = await import("./render");
    const { selected, sidebar } = await import("../state");
    localStorage.clear();
    const root = document.createElement("div");
    document.body.append(root);
    mountSidebar(root);
    expect(root.textContent).toContain("No projects yet");

    const cmd = row("p-cmd-dev", { kind: "command", name: "<b>dev</b>", state: { state: "notStarted" }, commandSlug: "dev" });
    sidebar.value = {
      projects: [
        {
          slug: "p",
          name: "Proj",
          path: "/p",
          folderMissing: true,
          agents: [row("p-agent-1", { busy: true })],
          commands: [cmd],
          terminals: [],
          notes: [],
        },
      ],
      other: [row("o-1", { kind: "terminal" })],
    };
    expect(root.querySelector('[role="tree"]')).not.toBeNull();
    expect(root.querySelectorAll("details.project")).toHaveLength(1);
    expect(root.querySelector(".project-warning")?.hasAttribute("hidden")).toBe(false);
    expect(root.querySelector('button[aria-label="New agent"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="New command"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="New terminal"]')).not.toBeNull();
    expect(root.querySelector('button[aria-label="Start <b>dev</b>"]')).not.toBeNull();
    expect(root.querySelector(".spinner")).not.toBeNull();
    // Names are text, never markup.
    expect(root.querySelector(".row-name b")).toBeNull();
    expect(root.querySelector(".other-sessions")?.hasAttribute("hidden")).toBe(false);

    root.querySelector<HTMLElement>('[data-id="p-agent-1"] .row')?.click();
    expect(selected.value).toBe("p-agent-1");
    expect(root.querySelector('[data-id="p-agent-1"] .row')?.getAttribute("aria-selected")).toBe("true");

    const details = root.querySelector("details.project") as HTMLDetailsElement;
    details.open = false;
    details.dispatchEvent(new Event("toggle"));
    expect(JSON.parse(localStorage.getItem("folded") ?? "[]")).toEqual(["p"]);
    sidebar.value = null;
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
});

describe("sidebar model changes", () => {
  async function setup(): Promise<{ root: HTMLElement; sidebar: typeof import("../state").sidebar; selected: typeof import("../state").selected }> {
    const { mountSidebar } = await import("./render");
    const state = await import("../state");
    const root = document.createElement("div");
    document.body.append(root);
    mountSidebar(root);
    return { root, ...state };
  }
  const project = (over: Partial<ProjectSection> = {}): ProjectSection => ({
    slug: "q",
    name: "Q",
    path: "/q",
    folderMissing: false,
    agents: [row("q-agent-1")],
    commands: [row("q-cmd-dev", { kind: "command", state: { state: "notStarted" }, commandSlug: "dev" })],
    terminals: [],
    notes: [],
    ...over,
  });

  test("selected is cleared when its row disappears", async () => {
    const { sidebar, selected } = await setup();
    sidebar.value = { projects: [project()], other: [] };
    selected.value = "q-agent-1";
    sidebar.value = { projects: [project({ agents: [] })], other: [] };
    expect(selected.value).toBeNull();
  });

  test("a missing folder disables start and add buttons but not stop", async () => {
    const { root, sidebar } = await setup();
    sidebar.value = { projects: [project({ folderMissing: true })], other: [] };
    expect(root.querySelector<HTMLButtonElement>(".row-action")?.disabled).toBe(true);
    for (const b of root.querySelectorAll<HTMLButtonElement>(".group-add:not([data-kind='note'])")) {
      expect(b.disabled).toBe(true);
    }
    sidebar.value = {
      projects: [
        project({
          folderMissing: true,
          commands: [row("q-cmd-dev", { kind: "command", commandSlug: "dev" })],
        }),
      ],
      other: [],
    };
    expect(root.querySelector<HTMLButtonElement>(".row-action")?.disabled).toBe(false);
  });

  test("orphan command rows get no play/stop button", async () => {
    const { root, sidebar } = await setup();
    sidebar.value = { projects: [], other: [row("o-1", { kind: "command", commandSlug: "x" })] };
    expect(root.querySelector(".other-sessions .row-action")).toBeNull();
  });

  test("changing a project's rows does not rewrite its unchanged name", async () => {
    const { root, sidebar } = await setup();
    sidebar.value = { projects: [project({ slug: "r" })], other: [] };
    const name = root.querySelector('[data-id="r"] .project-name');
    const observer = new MutationObserver(() => undefined);
    observer.observe(name as Node, { childList: true, characterData: true, subtree: true });
    sidebar.value = { projects: [project({ slug: "r", agents: [] })], other: [] };
    expect(observer.takeRecords()).toHaveLength(0);
  });
});

describe("notes group", () => {
  async function setup(over: Partial<ProjectSection> = {}): Promise<HTMLElement> {
    const { mountSidebar } = await import("./render");
    const state = await import("../state");
    const root = document.createElement("div");
    document.body.append(root);
    mountSidebar(root);
    state.sidebar.value = {
      projects: [
        {
          slug: "n",
          name: "N",
          path: "/n",
          folderMissing: false,
          agents: [],
          commands: [],
          terminals: [],
          notes: [row("ms-n-note-1", { kind: "note", name: "Ideas", state: { state: "notStarted" } })],
          ...over,
        },
      ],
      other: [],
    };
    return root;
  }

  test("a Notes group follows Terminals and its rows have no status or action", async () => {
    const root = await setup();
    const titles = [...root.querySelectorAll("details.project .group-title")].map((t) => t.textContent);
    expect(titles).toEqual(["Agents", "Commands", "Terminals", "Notes"]);
    const li = root.querySelector('[data-id="ms-n-note-1"]') as HTMLElement;
    expect(li.querySelector(".row-name")?.textContent).toBe("Ideas");
    expect(li.querySelector(".status")).toBeNull();
    expect(li.querySelector(".row-action")).toBeNull();
    expect(root.querySelector('button[aria-label="New note"]')).not.toBeNull();
  });

  test("the Notes add button stays enabled when the folder is missing", async () => {
    const root = await setup({ folderMissing: true });
    expect(root.querySelector<HTMLButtonElement>('.group-add[data-kind="note"]')?.disabled).toBe(false);
    expect(root.querySelector<HTMLButtonElement>('.group-add[data-kind="agent"]')?.disabled).toBe(true);
  });

  test("a note with unsaved text is marked", async () => {
    const root = await setup();
    const { edit } = await import("../notes/drafts");
    const { resetDrafts } = await import("../notes/drafts");
    const main = root.querySelector('[data-id="ms-n-note-1"] .row') as HTMLElement;
    expect(main.classList.contains("row-unsaved")).toBe(false);
    edit({ id: "ms-n-note-1", project: "n", name: "Ideas" }, "x");
    expect(main.classList.contains("row-unsaved")).toBe(true);
    expect(main.getAttribute("aria-label")).toBe("Ideas, unsaved");
    resetDrafts();
    expect(main.classList.contains("row-unsaved")).toBe(false);
    expect(main.hasAttribute("aria-label")).toBe(false);
  });
});

describe("keyboard menus and drop overrides", () => {
  async function setup(): Promise<{ root: HTMLElement; sidebar: typeof import("../state").sidebar }> {
    const { mountSidebar } = await import("./render");
    const state = await import("../state");
    const root = document.createElement("div");
    document.body.append(root);
    mountSidebar(root);
    state.sidebar.value = {
      projects: [
        {
          slug: "k",
          name: "K",
          path: "/k",
          folderMissing: false,
          agents: [row("k-agent-1"), row("k-agent-2")],
          commands: [],
          terminals: [],
          notes: [],
        },
      ],
      other: [],
    };
    return { root, sidebar: state.sidebar };
  }

  test("Shift+F10 opens one menu and a following contextmenu within 500 ms is ignored", async () => {
    const { root } = await setup();
    popupSpy.mockClear();
    const item = root.querySelector<HTMLElement>('[data-id="k-agent-1"] .row') as HTMLElement;
    item.dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true, cancelable: true }));
    item.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    expect(popupSpy).toHaveBeenCalledTimes(1);
  });

  test("a right click opens a menu", async () => {
    const { root } = await setup();
    popupSpy.mockClear();
    const item = root.querySelector<HTMLElement>('[data-id="k-agent-2"] .row') as HTMLElement;
    item.dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
    expect(popupSpy).toHaveBeenCalledTimes(1);
  });

  test("applyOverride drops the override when the row set differs", () => {
    const result = applyOverride([row("a"), row("b")], ["b", "a", "c"]);
    expect(result).toMatchObject({ settled: true });
    expect(result.rows.map((r) => r.id)).toEqual(["a", "b"]);
  });
});

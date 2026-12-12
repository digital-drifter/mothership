import { beforeEach, describe, expect, test, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  popup: vi.fn(async (_entries: unknown, _onPick: (id: string) => void, _at?: unknown): Promise<void> => undefined),
  addProject: vi.fn(async () => undefined),
  runProjectAction: vi.fn(async () => undefined),
}));
vi.mock("./sidebar/menus", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./sidebar/menus")>()),
  popup: mocks.popup,
}));
vi.mock("./sidebar/actions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./sidebar/actions")>()),
  addProject: mocks.addProject,
  runProjectAction: mocks.runProjectAction,
}));
import type { ProjectSection, Row, SidebarModel } from "./ipc";
import { mountRail } from "./rail";
import { activeProject, banner, OTHER, selected, sidebar } from "./state";
import { projectMenu } from "./sidebar/menus";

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

let root: HTMLElement;

function mount(projects: ProjectSection[]): void {
  sidebar.value = model(projects);
  mountRail(root);
}

function tile(slug: string): HTMLButtonElement {
  const found = root.querySelector<HTMLButtonElement>(`button.rail-tile[data-id="${slug}"]`);
  if (!found) throw new Error(`no tile for ${slug}`);
  return found;
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  activeProject.value = null;
  banner.value = null;
  localStorage.clear();
  mocks.popup.mockClear();
  mocks.addProject.mockClear();
  mocks.runProjectAction.mockClear();
  root = document.createElement("nav");
  const drag = document.createElement("div");
  drag.className = "rail-drag";
  root.append(drag);
  document.body.replaceChildren(root);
});

describe("project rail", () => {
  test("appends after the drag strip", () => {
    mount([project("a")]);
    expect(root.firstElementChild?.className).toBe("rail-drag");
    expect(root.querySelector(".rail-tiles")).not.toBeNull();
  });

  test("one tile per project with a two-letter label and its full name", () => {
    mount([project("es", { name: "EventSprout" }), project("mo", { name: "mothership" })]);
    const tiles = root.querySelectorAll<HTMLButtonElement>("button.rail-tile[data-id]");
    expect(Array.from(tiles).map((t) => t.querySelector(".rail-label")?.textContent)).toEqual(["ev", "mo"]);
    expect(tiles[0]?.getAttribute("aria-label")).toBe("EventSprout");
    expect(tiles[0]?.title).toBe("EventSprout");
  });

  test("the active tile is marked and a click changes it", () => {
    mount([project("a"), project("b")]);
    activeProject.value = "a";
    expect(tile("a").getAttribute("aria-current")).toBe("true");
    tile("b").click();
    expect(activeProject.value).toBe("b");
    expect(tile("a").hasAttribute("aria-current")).toBe(false);
    expect(tile("b").getAttribute("aria-current")).toBe("true");
  });

  test("a click restores the project's remembered selection", () => {
    mount([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
    tile("b").click();
    expect(selected.value).toBe("b1");
  });

  test("a tile shows the running dot only while something runs", () => {
    mount([
      project("a", { agents: [row("g")] }),
      project("b", { agents: [row("h", { state: { state: "exited", code: 0 } })] }),
    ]);
    expect(tile("a").querySelector(".rail-dot")).not.toBeNull();
    expect(tile("b").querySelector(".rail-dot")).toBeNull();
    expect(tile("a").getAttribute("aria-label")).toBe("a, running");
  });

  test("the dot goes away when the last session stops", () => {
    mount([project("a", { agents: [row("g")] })]);
    sidebar.value = model([project("a", { agents: [row("g", { state: { state: "exited", code: 0 } })] })]);
    expect(tile("a").querySelector(".rail-dot")).toBeNull();
    expect(tile("a").getAttribute("aria-label")).toBe("a");
  });

  test("a missing folder shows a warning mark instead of the dot", () => {
    mount([project("a", { folderMissing: true, agents: [row("g")] })]);
    expect(tile("a").querySelector(".rail-warning")).not.toBeNull();
    expect(tile("a").querySelector(".rail-dot")).toBeNull();
    expect(tile("a").getAttribute("aria-label")).toBe("a, folder missing");
  });

  test("the + tile adds a project", () => {
    mount([]);
    root.querySelector<HTMLButtonElement>(".rail-add")?.click();
    expect(mocks.addProject).toHaveBeenCalled();
    expect(root.querySelector(".rail-add")?.getAttribute("aria-label")).toBe("Add project");
  });

  test("the other-sessions tile appears only when there are any", () => {
    mount([project("a")]);
    expect(root.querySelector(".rail-other")).toBeNull();
    sidebar.value = model([project("a")], [row("x")]);
    root.querySelector<HTMLButtonElement>(".rail-other")?.click();
    expect(activeProject.value).toBe(OTHER);
    expect(root.querySelector(".rail-other")?.getAttribute("aria-current")).toBe("true");
  });

  test("right-click on a tile opens the project menu", () => {
    mount([project("a")]);
    tile("a").dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }),
    );
    expect(mocks.popup.mock.calls[0]?.[0]).toEqual(projectMenu());
  });

  test("picking from the project menu runs the action on that project", () => {
    mount([project("a")]);
    tile("a").dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }),
    );
    mocks.popup.mock.calls[0]?.[1]("rename");
    expect(mocks.runProjectAction).toHaveBeenCalledWith("rename", expect.objectContaining({ slug: "a" }));
  });

  test("a project menu that fails to open reports to the banner", async () => {
    mocks.popup.mockRejectedValueOnce(new Error("no menu"));
    const logged = vi.spyOn(console, "error").mockImplementation(() => undefined);
    mount([project("a")]);
    tile("a").dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }),
    );
    await vi.waitFor(() => expect(banner.value?.kind).toBe("error"));
    expect(banner.value?.text).toContain("no menu");
    expect(logged).not.toHaveBeenCalled();
    logged.mockRestore();
  });

  test("Shift+F10 on a tile opens the project menu", () => {
    mount([project("a")]);
    tile("a").dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true }));
    expect(mocks.popup).toHaveBeenCalledTimes(1);
    expect(mocks.popup.mock.calls[0]?.[0]).toEqual(projectMenu());
  });

  test("the contextmenu echo of Shift+F10 does not open a second menu", () => {
    mount([project("a")]);
    tile("a").dispatchEvent(new KeyboardEvent("keydown", { key: "F10", shiftKey: true, bubbles: true }));
    tile("a").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
    expect(mocks.popup).toHaveBeenCalledTimes(1);
  });

  test("arrow keys move focus between tiles", () => {
    mount([project("a"), project("b")]);
    tile("a").focus();
    tile("a").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
    expect(document.activeElement).toBe(tile("b"));
    tile("b").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }));
    expect(document.activeElement).toBe(tile("a"));
  });

  test("an unchanged model writes nothing to the rail", async () => {
    mount([project("a", { agents: [row("g")] }), project("b")]);
    activeProject.value = "a";
    const observer = new MutationObserver(() => undefined);
    observer.observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
    sidebar.value = model([project("a", { agents: [row("g")] }), project("b")]);
    await Promise.resolve();
    expect(observer.takeRecords()).toHaveLength(0);
  });
});

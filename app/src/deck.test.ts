import { beforeEach, describe, expect, test, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  startCommand: vi.fn(async () => undefined),
  stopSession: vi.fn(async () => undefined),
}));
vi.mock("./sidebar/actions", async (importOriginal) => ({
  ...(await importOriginal<typeof import("./sidebar/actions")>()),
  startCommand: mocks.startCommand,
  stopSession: mocks.stopSession,
}));

import { deckLists, mountDeck } from "./deck";
import type { ProjectSection, Row, SidebarModel } from "./ipc";
import { activeProject, deckOpen, OTHER, selected, sidebar } from "./state";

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

let root: HTMLElement;

function mount(): void {
  mountDeck(root);
}

/** Mounts with the model, makes its first project active and opens the deck. */
function open(m: SidebarModel = model([project("a", { commands: [cmd("c1")] })])): void {
  sidebar.value = m;
  activeProject.value = m.projects[0]?.slug ?? null;
  mount();
  deckOpen.value = true;
}

function isInert(): boolean {
  return root.inert === true || root.hasAttribute("inert");
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  activeProject.value = null;
  deckOpen.value = false;
  localStorage.clear();
  mocks.startCommand.mockClear();
  mocks.stopSession.mockClear();
  root = document.createElement("aside");
  document.body.replaceChildren(root);
});

describe("the Processes slideout", () => {
  test("deckLists splits commands into running and not running", () => {
    const p = project("a", {
      agents: [row("g")],
      commands: [
        cmd("c1"),
        cmd("c2", { state: { state: "notStarted" } }),
        cmd("c3", { state: { state: "exited", code: 1 } }),
      ],
    });
    expect(deckLists(p).running.map((r) => r.id)).toEqual(["c1"]);
    expect(deckLists(p).idle.map((r) => r.id)).toEqual(["c2", "c3"]);
  });

  test("the slideout is inert and off-screen while closed, and closed by default", () => {
    sidebar.value = model([project("a")]);
    activeProject.value = "a";
    mount();
    expect(deckOpen.value).toBe(false);
    expect(isInert()).toBe(true);
    expect(root.classList.contains("open")).toBe(false);
  });

  test("opening makes it interactive and gives it an accessible name", () => {
    open();
    expect(isInert()).toBe(false);
    expect(root.classList.contains("open")).toBe(true);
    expect(root.getAttribute("aria-label")).toBe("Processes");
  });

  test("the stored open state is restored", () => {
    localStorage.setItem("deckOpen", "true");
    mount();
    expect(deckOpen.value).toBe(true);
  });

  test("a change of the open state is stored", () => {
    mount();
    deckOpen.value = true;
    expect(localStorage.getItem("deckOpen")).toBe("true");
    deckOpen.value = false;
    expect(localStorage.getItem("deckOpen")).toBe("false");
  });

  test("a running card stops its command and selects it by name", () => {
    open(model([project("a", { commands: [cmd("c1", { name: "Admin" })] })]));
    root.querySelector<HTMLButtonElement>('.deck-card [aria-label="Stop Admin"]')!.click();
    expect(mocks.stopSession).toHaveBeenCalledWith(expect.objectContaining({ id: "c1" }));
    root.querySelector<HTMLButtonElement>(".deck-card-name")!.click();
    expect(selected.value).toBe("c1");
  });

  test("Run starts a command that is not running", () => {
    const section = project("a", { commands: [cmd("c2", { state: { state: "notStarted" } })] });
    open(model([section]));
    root.querySelector<HTMLButtonElement>(".deck-run")!.click();
    expect(mocks.startCommand).toHaveBeenCalledWith(
      expect.objectContaining({ slug: "a" }),
      expect.objectContaining({ id: "c2" }),
    );
  });

  test("Run is disabled when the folder is missing", () => {
    const section = project("a", { folderMissing: true, commands: [cmd("c2", { state: { state: "notStarted" } })] });
    open(model([section]));
    expect(root.querySelector<HTMLButtonElement>(".deck-run")!.disabled).toBe(true);
  });

  test("an exited command shows its exit only on the status mark", () => {
    open(model([project("a", { commands: [cmd("c3", { state: { state: "exited", code: 1 } })] })]));
    const item = root.querySelector(".deck-item");
    expect(item?.textContent).not.toContain("Exited");
    expect(item?.querySelector(".status")?.getAttribute("aria-label")).toBe("Exited (code 1)");
  });

  test("Stop all stops every running command and is hidden when none run", () => {
    open(model([project("a", { commands: [cmd("c1"), cmd("c2")] })]));
    const stopAll = root.querySelector<HTMLButtonElement>(".deck-stop-all")!;
    expect(stopAll.hidden).toBe(false);
    stopAll.click();
    expect(mocks.stopSession).toHaveBeenCalledTimes(2);

    sidebar.value = model([project("a", { commands: [cmd("c1", { state: { state: "notStarted" } })] })]);
    expect(stopAll.hidden).toBe(true);
  });

  test("a project without commands says so", () => {
    open(model([project("a")]));
    expect(root.querySelector(".deck-empty")?.textContent).toBe("No commands in this project.");
  });

  test("Close and Escape close it", () => {
    open();
    root.querySelector<HTMLButtonElement>(".deck-close")!.click();
    expect(deckOpen.value).toBe(false);
    deckOpen.value = true;
    root.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(deckOpen.value).toBe(false);
  });

  test("opening it focuses its first enabled control", () => {
    open(model([project("a", { commands: [cmd("c2", { state: { state: "notStarted" } })] })]));
    expect(document.activeElement).toBe(root.querySelector(".deck-close"));
    deckOpen.value = false;
    sidebar.value = model([project("a", { commands: [cmd("c1")] })]);
    deckOpen.value = true;
    expect(document.activeElement).toBe(root.querySelector(".deck-stop-all"));
  });

  test("a restored open state does not take the focus", () => {
    const elsewhere = document.createElement("button");
    document.body.append(elsewhere);
    elsewhere.focus();
    localStorage.setItem("deckOpen", "true");
    sidebar.value = model([project("a", { commands: [cmd("c1")] })]);
    activeProject.value = "a";
    mount();
    expect(root.classList.contains("open")).toBe(true);
    expect(document.activeElement).toBe(elsewhere);
  });

  test("closing with the focus inside moves it to the header's Processes button", () => {
    const processes = document.createElement("button");
    processes.className = "header-processes";
    document.body.append(processes);
    open();
    expect(root.contains(document.activeElement)).toBe(true);
    root.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.activeElement).toBe(processes);
  });

  test("closing with the focus elsewhere leaves it there", () => {
    const processes = document.createElement("button");
    processes.className = "header-processes";
    const elsewhere = document.createElement("button");
    document.body.append(processes, elsewhere);
    open();
    elsewhere.focus();
    deckOpen.value = false;
    expect(document.activeElement).toBe(elsewhere);
  });

  test("it closes itself when there is no project to show, keeping the stored preference", () => {
    open();
    expect(isInert()).toBe(false);
    activeProject.value = OTHER;
    expect(isInert()).toBe(true);
    expect(root.classList.contains("open")).toBe(false);
    expect(deckOpen.value).toBe(true);
  });
});

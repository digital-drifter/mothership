import { beforeEach, describe, expect, test } from "vitest";
import { headerText, mountHeader } from "./header";
import type { ProjectSection, Row, SidebarModel } from "./ipc";
import { isMac, paletteShortcut } from "./platform";
import { activeProject, deckOpen, OTHER, paletteOpen, selected, sidebar } from "./state";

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

function mount(m: SidebarModel = model([project("a")])): void {
  sidebar.value = m;
  activeProject.value = m.projects[0]?.slug ?? null;
  mountHeader(root);
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  activeProject.value = null;
  deckOpen.value = false;
  paletteOpen.value = false;
  root = document.createElement("header");
  document.body.replaceChildren(root);
});

describe("header text", () => {
  test("headerText names the selected row, its kind and its project", () => {
    const m = model([
      project("es", { name: "EventSprout", commands: [row("c", { kind: "command", name: "Dev Server" })] }),
    ]);
    expect(headerText(m, "c", "es")).toEqual({ name: "Dev Server", context: "command · EventSprout" });
  });

  test("headerText for a row outside every project", () => {
    expect(headerText(model([], [row("x", { kind: "terminal", name: "T" })]), "x", OTHER)).toEqual({
      name: "T",
      context: "terminal · other",
    });
  });

  test("headerText with nothing selected is the project name alone", () => {
    expect(headerText(model([project("es", { name: "EventSprout" })]), null, "es")).toEqual({
      name: "EventSprout",
      context: "",
    });
    expect(headerText(null, null, null)).toEqual({ name: "", context: "" });
  });
});

describe("header drag region", () => {
  test("on macOS the name and context are window drag regions", () => {
    sidebar.value = model([project("a")]);
    activeProject.value = "a";
    mountHeader(root, true);
    expect(root.querySelector(".header-name")?.hasAttribute("data-tauri-drag-region")).toBe(true);
    expect(root.querySelector(".header-context")?.hasAttribute("data-tauri-drag-region")).toBe(true);
  });

  test("elsewhere a double-click on the name cannot maximise the window", () => {
    sidebar.value = model([project("a")]);
    activeProject.value = "a";
    mountHeader(root, false);
    expect(root.querySelector(".header-name")).not.toBeNull();
    expect(root.querySelector("[data-tauri-drag-region]")).toBeNull();
  });
});

describe("header buttons", () => {
  test("the Actions button shows the shortcut and opens the palette", () => {
    mount();
    const b = root.querySelector<HTMLButtonElement>(".header-actions")!;
    expect(b.textContent).toContain(paletteShortcut(isMac(navigator.userAgent)).label);
    b.click();
    expect(paletteOpen.value).toBe(true);
  });

  test("the Processes button counts running commands and toggles the slideout", () => {
    mount(
      model([
        project("a", {
          commands: [
            row("c1", { kind: "command" }),
            row("c2", { kind: "command" }),
            row("c3", { kind: "command", state: { state: "notStarted" } }),
          ],
        }),
      ]),
    );
    const b = root.querySelector<HTMLButtonElement>(".header-processes")!;
    expect(b.querySelector(".header-count")?.textContent).toBe("2");
    expect(b.querySelector(".status.running")).not.toBeNull();
    expect(b.querySelector(".status.running")?.getAttribute("aria-hidden")).toBe("true");
    expect(b.getAttribute("aria-label")).toBe("Processes, 2 running");
    expect(b.getAttribute("aria-pressed")).toBe("false");
    b.click();
    expect(deckOpen.value).toBe(true);
    expect(b.getAttribute("aria-pressed")).toBe("true");
  });

  test("with nothing running the Processes button has no dot and no number", () => {
    mount(model([project("a", { commands: [row("c", { kind: "command", state: { state: "notStarted" } })] })]));
    const b = root.querySelector<HTMLButtonElement>(".header-processes")!;
    expect(b.querySelector(".header-count")?.textContent).toBe("");
    expect(b.querySelector(".status")).toBeNull();
    expect(b.getAttribute("aria-label")).toBe("Processes");
  });

  test("the Processes button is hidden for other sessions and with no project", () => {
    mount(model([], [row("x")]));
    activeProject.value = OTHER;
    expect(root.querySelector<HTMLButtonElement>(".header-processes")!.hidden).toBe(true);
    activeProject.value = null;
    expect(root.querySelector<HTMLButtonElement>(".header-processes")!.hidden).toBe(true);
  });

  test("the header follows the selection", () => {
    mount(model([project("a", { name: "Alpha", terminals: [row("t", { kind: "terminal", name: "Shell" })] })]));
    expect(root.querySelector(".header-name")?.textContent).toBe("Alpha");
    selected.value = "t";
    expect(root.querySelector(".header-name")?.textContent).toBe("Shell");
    expect(root.querySelector(".header-context")?.textContent).toBe("terminal · Alpha");
  });
});

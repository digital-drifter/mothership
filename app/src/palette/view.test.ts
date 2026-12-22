import { beforeEach, describe, expect, test, vi } from "vitest";

const mocks = vi.hoisted(() => ({
  openSettings: vi.fn(async (): Promise<void> => undefined),
}));
vi.mock("../ipc", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../ipc")>();
  return { ...actual, api: { ...actual.api, openSettings: mocks.openSettings } };
});
import type { ProjectSection, Row, SidebarModel } from "../ipc";
import { isMac } from "../platform";
import { activeProject, banner, paletteOpen, selected, sidebar } from "../state";
import { mountPalette } from "./view";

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

const mac = isMac(navigator.userAgent);
const shortcutKeys: KeyboardEventInit = { key: "k", metaKey: mac, ctrlKey: !mac, shiftKey: !mac };
const openAgentMenu = vi.fn(async (_section: ProjectSection): Promise<void> => undefined);
const focusDetail = vi.fn((): void => undefined);

let root: HTMLElement;

function mount(m: SidebarModel = model([project("a")])): void {
  sidebar.value = m;
  activeProject.value = m.projects[0]?.slug ?? null;
  mountPalette(root, { openAgentMenu, focusDetail });
}

/** Mounts with the model, makes its first project active and opens the palette. */
function open(m: SidebarModel = model([project("a")])): void {
  mount(m);
  paletteOpen.value = true;
}

/** Dispatches a keydown on the focused element (or the body), as the keyboard would. */
function press(init: KeyboardEventInit): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  (document.activeElement ?? document.body).dispatchEvent(event);
  return event;
}

function key(name: string): KeyboardEvent {
  return press({ key: name });
}

function dialog(): HTMLDialogElement {
  return root.querySelector<HTMLDialogElement>("dialog.palette")!;
}

function input(): HTMLInputElement {
  return root.querySelector<HTMLInputElement>(".palette input")!;
}

function options(): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>('[role="option"]'));
}

function highlighted(): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>('[role="option"][aria-selected="true"]'));
}

function type(text: string): void {
  input().value = text;
  input().dispatchEvent(new Event("input", { bubbles: true }));
}

function optionText(option: HTMLElement): string {
  return option.querySelector(".palette-label")?.textContent ?? "";
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  activeProject.value = null;
  paletteOpen.value = false;
  banner.value = null;
  mocks.openSettings.mockReset();
  mocks.openSettings.mockResolvedValue(undefined);
  openAgentMenu.mockClear();
  focusDetail.mockReset();
  root = document.createElement("div");
  document.body.replaceChildren(root);
});

describe("the action palette", () => {
  test("the shortcut opens and closes the palette, and stops the event", () => {
    mount();
    const reached = vi.fn();
    document.body.addEventListener("keydown", reached);
    const e = press({ key: "k", metaKey: mac, ctrlKey: !mac, shiftKey: !mac });
    expect(paletteOpen.value).toBe(true);
    expect(e.defaultPrevented).toBe(true);
    expect(reached).not.toHaveBeenCalled();
    expect(dialog().hasAttribute("open")).toBe(true);
    press({ key: "k", metaKey: mac, ctrlKey: !mac, shiftKey: !mac });
    expect(paletteOpen.value).toBe(false);
    expect(dialog().hasAttribute("open")).toBe(false);
    document.body.removeEventListener("keydown", reached);
  });

  test("the shortcut does nothing while another dialog is open", () => {
    mount();
    const other = document.createElement("dialog");
    other.className = "app-dialog";
    document.body.append(other);
    other.showModal();
    const e = press(shortcutKeys);
    expect(paletteOpen.value).toBe(false);
    expect(e.defaultPrevented).toBe(false);
    other.remove();
  });

  test("other keys are left alone", () => {
    mount();
    const e = press({ key: "k" });
    expect(paletteOpen.value).toBe(false);
    expect(e.defaultPrevented).toBe(false);
  });

  test("opening focuses an empty input and highlights the first entry", () => {
    open();
    type("note");
    paletteOpen.value = false;
    paletteOpen.value = true;
    expect(document.activeElement).toBe(input());
    expect(input().value).toBe("");
    expect(input().getAttribute("role")).toBe("combobox");
    const first = options()[0]!;
    expect(first.getAttribute("aria-selected")).toBe("true");
    expect(highlighted()).toHaveLength(1);
    expect(input().getAttribute("aria-activedescendant")).toBe(first.id);
    expect(input().getAttribute("aria-controls")).toBe(root.querySelector('[role="listbox"]')!.id);
  });

  test("typing filters and re-highlights the first match", () => {
    open();
    key("ArrowDown");
    type("settings");
    expect(options().map(optionText)).toEqual(["Settings…"]);
    expect(options()[0]!.getAttribute("aria-selected")).toBe("true");
    expect(input().getAttribute("aria-activedescendant")).toBe(options()[0]!.id);
  });

  test("ArrowDown and ArrowUp move the highlight and wrap", () => {
    open();
    const all = options();
    expect(key("ArrowUp").defaultPrevented).toBe(true);
    expect(highlighted()).toEqual([all[all.length - 1]]);
    key("ArrowDown");
    expect(highlighted()).toEqual([all[0]]);
    key("ArrowDown");
    expect(highlighted()).toEqual([all[1]]);
    expect(input().getAttribute("aria-activedescendant")).toBe(all[1]!.id);
  });

  test("Enter runs the highlighted entry and closes", async () => {
    open();
    type("settings");
    key("Enter");
    expect(paletteOpen.value).toBe(false);
    await vi.waitFor(() => expect(mocks.openSettings).toHaveBeenCalledTimes(1));
  });

  test("clicking an entry runs it and closes", async () => {
    open(model([project("a", { terminals: [row("t1"), row("t2")] })]));
    const target = options().find((o) => optionText(o) === "t2")!;
    target.click();
    expect(paletteOpen.value).toBe(false);
    await vi.waitFor(() => expect(selected.value).toBe("t2"));
  });

  test("Escape and a backdrop click close without running anything", async () => {
    open(model([project("a", { terminals: [row("t1")] })]));
    dialog().dispatchEvent(new Event("cancel", { cancelable: true }));
    expect(paletteOpen.value).toBe(false);
    expect(dialog().hasAttribute("open")).toBe(false);

    paletteOpen.value = true;
    dialog().dispatchEvent(new MouseEvent("click", { bubbles: true }));
    expect(paletteOpen.value).toBe(false);

    paletteOpen.value = true;
    dialog().removeAttribute("open"); // closed by the browser, not through the signal
    dialog().dispatchEvent(new Event("close"));
    expect(paletteOpen.value).toBe(false);

    await Promise.resolve();
    expect(selected.value).toBeNull();
    expect(mocks.openSettings).not.toHaveBeenCalled();
  });

  test("a click inside the palette but not on an entry keeps it open", () => {
    open();
    input().click();
    root.querySelector<HTMLElement>(".palette-footer")!.click();
    expect(paletteOpen.value).toBe(true);
  });

  test("no match shows No matches and Enter does nothing", async () => {
    open();
    const empty = root.querySelector<HTMLElement>(".palette-empty")!;
    expect(empty.hidden).toBe(true);
    type("zzz nothing");
    expect(options()).toHaveLength(0);
    expect(empty.hidden).toBe(false);
    expect(empty.textContent).toBe("No matches");
    expect(input().hasAttribute("aria-activedescendant")).toBe(false);
    expect(() => key("Enter")).not.toThrow();
    expect(() => key("ArrowDown")).not.toThrow();
    expect(paletteOpen.value).toBe(true);
    await Promise.resolve();
    expect(banner.value).toBeNull();
  });

  test("closing returns focus to where it was", () => {
    mount();
    const button = document.createElement("button");
    document.body.append(button);
    button.focus();
    paletteOpen.value = true;
    expect(document.activeElement).toBe(input());
    paletteOpen.value = false;
    expect(document.activeElement).toBe(button);
  });

  test("closing leaves focus alone when the old element is gone", () => {
    mount();
    const button = document.createElement("button");
    document.body.append(button);
    button.focus();
    paletteOpen.value = true;
    button.remove();
    const elsewhere = document.createElement("button");
    document.body.append(elsewhere);
    elsewhere.focus();
    paletteOpen.value = false;
    expect(document.activeElement).toBe(elsewhere);
  });

  test("choosing a Go to entry leaves the focus on what it selected", async () => {
    const detail = document.createElement("textarea");
    const button = document.createElement("button");
    document.body.append(detail, button);
    focusDetail.mockImplementation(() => detail.focus());
    mount(model([project("a", { terminals: [row("t1", { name: "shell" })] })]));
    button.focus();
    paletteOpen.value = true;
    type("shell");
    key("Enter");
    await vi.waitFor(() => expect(selected.value).toBe("t1"));
    await vi.waitFor(() => expect(document.activeElement).toBe(detail));
  });

  test("choosing an action other than Go to returns the focus to where it was", async () => {
    const button = document.createElement("button");
    document.body.append(button);
    mount();
    button.focus();
    paletteOpen.value = true;
    type("settings");
    key("Enter");
    await vi.waitFor(() => expect(mocks.openSettings).toHaveBeenCalled());
    expect(focusDetail).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(button);
  });

  test("a failing action reports to the banner", async () => {
    mocks.openSettings.mockRejectedValue(new Error("no settings window"));
    open();
    type("settings");
    key("Enter");
    await vi.waitFor(() => expect(banner.value?.kind).toBe("error"));
    expect(banner.value?.text).toContain("no settings window");
  });

  test("a late close event does not shut a palette that is open", () => {
    open();
    dialog().dispatchEvent(new Event("close"));
    expect(paletteOpen.value).toBe(true);
    expect(dialog().hasAttribute("open")).toBe(true);
  });

  test("the list is rebuilt when the model changes while open and the highlight stays in range", () => {
    open(model([project("a", { commands: [cmd("c1"), cmd("c2")] })]));
    for (let i = 0; i < 20; i++) key("ArrowUp"); // somewhere near the end: "New command…"
    expect(optionText(highlighted()[0]!)).toBe("command…");
    sidebar.value = model([project("a")]);
    expect(root.querySelectorAll('[role="option"][aria-selected="true"]')).toHaveLength(1);
    expect(options().some((o) => optionText(o) === "c1")).toBe(false);
    expect(optionText(highlighted()[0]!)).toBe("command…");
    expect(input().getAttribute("aria-activedescendant")).toBe(highlighted()[0]!.id);
  });

  test("when the highlighted entry goes away the highlight is clamped into the list", () => {
    open(model([project("a", { commands: [cmd("c1"), cmd("c2")] })]));
    key("ArrowUp"); // the last entry: Go to c2
    expect(optionText(highlighted()[0]!)).toBe("c2");
    sidebar.value = model([project("a")]);
    expect(highlighted()).toEqual([options()[options().length - 1]]);
    expect(optionText(highlighted()[0]!)).toBe("Settings…");
  });

  test("the highlighted entry keeps the highlight when another row's change alters the list", () => {
    const before = model([
      project("a", { commands: [cmd("c2", { state: { state: "notStarted" } })], terminals: [row("t1")] }),
    ]);
    open(before);
    while (optionText(highlighted()[0]!) !== "t1") key("ArrowDown");
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    sidebar.value = model([project("a", { commands: [cmd("c2")], terminals: [row("t1")] })]);
    expect(options().some((o) => o.textContent?.includes("Restart"))).toBe(true);
    expect(highlighted()).toHaveLength(1);
    expect(optionText(highlighted()[0]!)).toBe("t1");
    expect(scroll).not.toHaveBeenCalled();
    delete (Element.prototype as Partial<Element>).scrollIntoView;
  });

  test("a model change that keeps the same entries keeps the highlight", () => {
    open(model([project("a", { terminals: [row("t1")] })]));
    key("ArrowDown");
    key("ArrowDown");
    const before = highlighted()[0]!.id;
    sidebar.value = model([project("a", { terminals: [row("t1", { busy: true })] })]);
    expect(highlighted()[0]!.id).toBe(before);
  });

  test("section headings appear only for sections with entries", () => {
    open(model([project("a", { terminals: [row("t1")] })]));
    const headings = (): string[] =>
      Array.from(root.querySelectorAll(".palette-heading")).map((h) => h.textContent ?? "");
    expect(headings()).toEqual(["Actions", "Go to"]);
    type("t1");
    expect(headings()).toEqual(["Go to"]);
    type("settings");
    expect(headings()).toEqual(["Actions"]);
    type("zzz");
    expect(headings()).toEqual([]);
  });

  test("Go to entries show the row's status mark and project", () => {
    open(model([project("a", { name: "Alpha", terminals: [row("t1")] })]));
    const option = options().find((o) => optionText(o) === "t1")!;
    expect(option.querySelector(".status.running")).not.toBeNull();
    expect(option.querySelector(".palette-hint")?.textContent).toBe("Alpha");
  });

  test("the footer shows the key hints", () => {
    open();
    expect(root.querySelector(".palette-footer")?.textContent).toContain("navigate");
    expect(root.querySelector(".palette-footer")?.textContent).toContain("execute");
    expect(root.querySelector(".palette-footer")?.textContent).toContain("close");
  });
});

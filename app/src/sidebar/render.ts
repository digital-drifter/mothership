import { effect } from "@preact/signals-core";
import { homeDir } from "@tauri-apps/api/path";
import type Sortable from "sortablejs";
import { api, type ItemKind, type ProjectSection, type Row, type SidebarModel } from "../ipc";
import { markRow, markSection } from "../marks";
import { unsaved } from "../notes/drafts";
import { isMac } from "../platform";
import { allRows, openRow, resolveActive, sectionOf, shortenHome } from "../project";
import { activeProject, banner, OTHER, selected, sidebar } from "../state";
import { setStatus, statusMark, statusOf } from "../status";
import {
  addProject,
  newAgent,
  newCommand,
  newCustomAgent,
  newNote,
  newTerminal,
  runCommandAction,
  runNoteAction,
  runSessionAction,
  startCommand,
  stopSession,
} from "./actions";
import { applyOverride, isDragging, makeSortable } from "./drag";
import { agentPlusMenu, commandMenu, type MenuEntry, noteMenu, popup, sessionMenu } from "./menus";
import { attachTreeKeys, syncTabindex } from "./tree-keys";

export { runningSessionCount } from "./actions";

export function rowSignature(item: unknown): string {
  return JSON.stringify(item);
}

/**
 * Makes `list`'s children match `rows`, keyed by `data-id`. Existing elements are reused,
 * missing ones created with `make`, stale ones removed, and order fixed. `update` runs only
 * for new elements and for rows whose JSON differs from the `data-sig` stored on the element.
 * Nothing is written to the DOM when nothing changed.
 */
export function reconcileRows<T extends { id: string }>(
  list: HTMLElement,
  rows: T[],
  make: (r: T) => HTMLElement,
  update: (el: HTMLElement, r: T) => void,
): void {
  const existing = new Map<string, HTMLElement>();
  for (const child of Array.from(list.children) as HTMLElement[]) {
    if (child.dataset.id !== undefined) existing.set(child.dataset.id, child);
  }
  const wanted = new Set(rows.map((r) => r.id));
  for (const [id, el] of existing) {
    if (!wanted.has(id)) el.remove();
  }
  rows.forEach((r, index) => {
    let el = existing.get(r.id);
    if (!el) {
      el = make(r);
      el.dataset.id = r.id;
    }
    if (list.children[index] !== el) list.insertBefore(el, list.children[index] ?? null);
    const sig = rowSignature(r);
    if (el.dataset.sig !== sig) {
      update(el, r);
      el.dataset.sig = sig;
    }
  });
}

const GROUPS: { kind: ItemKind; key: "agents" | "commands" | "terminals" | "notes"; title: string; add: string }[] = [
  { kind: "agent", key: "agents", title: "Agents", add: "New agent" },
  { kind: "command", key: "commands", title: "Commands", add: "New command" },
  { kind: "terminal", key: "terminals", title: "Terminals", add: "New terminal" },
  { kind: "note", key: "notes", title: "Notes", add: "New note" },
];

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function makeRow(row: Row, withAction = true): HTMLElement {
  const li = el("li", "row-item");
  li.setAttribute("role", "none");
  const main = el("div", "row");
  main.setAttribute("role", "treeitem");
  main.setAttribute("tabindex", "-1");
  main.setAttribute("aria-selected", "false");
  if (row.kind !== "note") main.append(statusMark(row));
  main.append(el("span", "row-name"), el("span", "row-detail"));
  li.append(main);
  if (row.kind === "command" && withAction) {
    const action = el("button", "row-action");
    action.type = "button";
    li.append(action);
  }
  return li;
}

/** Flags a note row whose text isn't on disk yet. Writes only what differs. */
function markUnsaved(main: HTMLElement): void {
  const id = main.parentElement?.dataset.id;
  const on = id !== undefined && unsaved.peek().has(id);
  if (main.classList.contains("row-unsaved") !== on) main.classList.toggle("row-unsaved", on);
  const label = on ? `${main.querySelector(".row-name")?.textContent ?? ""}, unsaved` : null;
  if (main.getAttribute("aria-label") === label) return;
  if (label === null) main.removeAttribute("aria-label");
  else main.setAttribute("aria-label", label);
}

function markUnsavedNotes(root: HTMLElement): void {
  for (const main of root.querySelectorAll<HTMLElement>('.row[data-kind="note"]')) markUnsaved(main);
}

function updateRow(li: HTMLElement, row: Row): void {
  const main = li.querySelector<HTMLElement>(".row");
  const status = li.querySelector<HTMLElement>(".status");
  const name = li.querySelector<HTMLElement>(".row-name");
  const detail = li.querySelector<HTMLElement>(".row-detail");
  if (!main || !name || !detail) return;
  name.textContent = row.name;
  main.dataset.kind = row.kind;
  if (row.kind === "note") {
    markUnsaved(main);
    return;
  }
  if (!status) return;
  setStatus(status, row);
  // Agents and commands show their exit only on the status mark, which leaves room for the name.
  detail.textContent = row.kind === "terminal" && row.state.state === "exited" ? statusOf(row).label : "";
  const action = li.querySelector<HTMLButtonElement>(".row-action");
  if (action) {
    const running = row.state.state === "running";
    const verb = row.stopping ? "Stopping" : running ? "Stop" : "Start";
    action.dataset.action = row.stopping ? "stopping" : running ? "stop" : "start";
    action.setAttribute("aria-label", `${verb} ${row.name}`);
    action.title = `${verb} ${row.name}`;
    action.textContent = running ? "■" : "▶";
  }
}

/** Drop orders kept until the model catches up, keyed by `project:kind`. */
const overrides = new Map<string, { ids: string[]; saved: boolean }>();

/**
 * Drops overrides the model has outgrown: the first model after the save succeeded is
 * authoritative, and so is one for a project that is gone. `reset` lists project slugs whose
 * elements must be refreshed even if their data is unchanged.
 */
function settleOverrides(model: SidebarModel | null): string[] {
  const reset: string[] = [];
  for (const [key, override] of overrides) {
    const slug = key.slice(0, key.lastIndexOf(":"));
    if (!model?.projects.some((p) => p.slug === slug)) overrides.delete(key);
    else if (override.saved) {
      overrides.delete(key);
      reset.push(slug);
    }
  }
  return reset;
}
const sortablesOf = new WeakMap<HTMLElement, Sortable[]>();

/** A project's groups and rows, built once per project and kept while the project exists. */
function makeProject(slug: string): HTMLElement {
  const node = el("div", "project");
  node.dataset.id = slug;
  const sortables: Sortable[] = [];
  for (const group of GROUPS) {
    const section = el("div", "group");
    const header = el("div", "group-header");
    const add = el("button", "group-add", "+");
    add.type = "button";
    add.dataset.kind = group.kind;
    add.setAttribute("aria-label", group.add);
    add.title = group.add;
    header.append(el("h3", "group-title", group.title), add);
    const list = el("ul", "group-list");
    list.setAttribute("role", "group");
    list.setAttribute("aria-label", group.title);
    list.dataset.kind = group.kind;
    section.append(header, list);
    node.append(section);
    const key = `${slug}:${group.kind}`;
    sortables.push(
      makeSortable(
        list,
        slug,
        group.kind,
        (ids) => overrides.set(key, { ids, saved: false }),
        ({ ids, failed }) => {
          if (ids && !failed) overrides.set(key, { ids, saved: true });
          else overrides.delete(key);
          if (failed) node.dataset.sig = "";
          hooks.rerender();
        },
      ),
    );
  }
  sortablesOf.set(node, sortables);
  return node;
}

function updateProject(node: HTMLElement, project: ProjectSection): void {
  for (const group of GROUPS) {
    const list = node.querySelector<HTMLElement>(`.group-list[data-kind="${group.kind}"]`);
    if (!list) continue;
    const key = `${project.slug}:${group.kind}`;
    const { rows, settled } = applyOverride(project[group.key], overrides.get(key)?.ids);
    if (settled) overrides.delete(key);
    reconcileRows(list, rows, makeRow, updateRow);
  }
  // A project whose folder is missing can't start sessions, and a session is stopped only once.
  for (const button of node.querySelectorAll<HTMLButtonElement>(".group-add, .row-action")) {
    const disabled =
      button.dataset.action === "stopping" ||
      (project.folderMissing &&
        ((button.classList.contains("group-add") && button.dataset.kind !== "note") ||
          button.dataset.action === "start"));
    if (button.disabled !== disabled) button.disabled = disabled;
  }
}

function setText(node: HTMLElement, text: string): void {
  if (node.textContent !== text) node.textContent = text;
}

function setHidden(node: HTMLElement, hidden: boolean): void {
  if (node.hidden !== hidden) node.hidden = hidden;
}

function setAttr(node: HTMLElement, name: string, value: string): void {
  if (node.getAttribute(name) !== value) node.setAttribute(name, value);
}

const hooks: { rerender: () => void } = { rerender: () => undefined };

function showError(error: unknown): void {
  banner.value = { kind: "error", text: String(error) };
}

/** Opens the menu of agents to start in the project (the agents "+" button, and the palette). */
export async function openAgentMenu(section: ProjectSection, at?: { x: number; y: number }): Promise<void> {
  try {
    const { agents } = await api.getSettings();
    await popup(
      agentPlusMenu(agents),
      (id) => {
        if (id === "custom") void newCustomAgent(section);
        else {
          const agent = agents.find((a) => `agent:${a.id}` === id);
          if (agent) void newAgent(section, agent);
        }
      },
      at,
    );
  } catch (error) {
    showError(error);
  }
}

/**
 * Shows the active project (or Other sessions) in `root`: a header, then its groups and rows.
 * On macOS (`mac`) the header is part of the window drag region.
 */
export function mountSidebar(root: HTMLElement, mac: boolean = isMac(navigator.userAgent)): void {
  const head = el("div", "side-head");
  const name = el("div", "side-name");
  const path = el("div", "side-path");
  if (mac) for (const node of [head, name, path]) node.setAttribute("data-tauri-drag-region", "");
  head.append(name, path);

  const tree = el("div", "sidebar-tree");
  tree.setAttribute("role", "tree");
  const otherBox = el("div", "other-sessions");
  const otherList = el("ul", "group-list");
  otherList.setAttribute("role", "group");
  otherList.setAttribute("aria-label", "Other sessions");
  otherBox.append(otherList);

  const empty = el("div", "sidebar-empty");
  const add = el("button", "add-project", "Add Project…");
  add.type = "button";
  add.addEventListener("click", () => void addProject());
  empty.append(el("p", undefined, "No projects yet"), add);
  root.replaceChildren(head, tree, empty);

  /** One element per project, created when first shown; only the shown one is in the tree. */
  const sections = new Map<string, HTMLElement>();
  let home: string | null = null;
  homeDir().then(
    (dir) => {
      home = dir;
      render();
    },
    // Without the home folder the full path is shown.
    () => undefined,
  );

  function dropGone(model: SidebarModel | null): void {
    for (const [slug, node] of sections) {
      if (model?.projects.some((p) => p.slug === slug)) continue;
      for (const sortable of sortablesOf.get(node) ?? []) sortable.destroy();
      sortablesOf.delete(node);
      sections.delete(slug);
      node.remove();
    }
  }

  function sectionNode(project: ProjectSection): HTMLElement {
    let node = sections.get(project.slug);
    if (!node) {
      node = makeProject(project.slug);
      sections.set(project.slug, node);
    }
    const sig = rowSignature(project);
    if (node.dataset.sig !== sig) {
      updateProject(node, project);
      node.dataset.sig = sig;
    }
    return node;
  }

  function renderHead(title: string, project: ProjectSection | null): void {
    setText(name, title);
    setAttr(tree, "aria-label", title);
    setHidden(path, project === null);
    if (!project) return;
    setText(path, project.folderMissing ? "Folder missing" : shortenHome(project.path, home));
    if (path.classList.contains("side-warning") !== project.folderMissing) {
      path.classList.toggle("side-warning", project.folderMissing);
    }
    if (path.title !== project.path) path.title = project.path;
  }

  /** Puts the focus back in the sidebar after the section that held it left the tree. */
  function refocus(): void {
    const target =
      tree.querySelector<HTMLElement>('.row[aria-selected="true"]') ??
      tree.querySelector<HTMLElement>('[role="treeitem"][tabindex="0"]') ??
      root.querySelector<HTMLElement>("button:not(:disabled), [tabindex]");
    target?.focus();
  }

  function render(): void {
    if (isDragging()) return;
    const hadFocus = tree.contains(document.activeElement);
    const model = sidebar.peek();
    dropGone(model);
    const shown = model ? resolveActive(model, activeProject.peek()) : null;
    const section = sectionOf(model, shown);
    const project = section && markSection(section);
    let content: HTMLElement | null = null;
    if (model && shown === OTHER) {
      reconcileRows(otherList, model.other.map(markRow), (r) => makeRow(r, false), updateRow);
      content = otherBox;
      renderHead("Other sessions", null);
    } else if (project) {
      content = sectionNode(project);
      renderHead(project.name, project);
    }
    if (content && (tree.firstElementChild !== content || tree.childElementCount !== 1)) {
      tree.replaceChildren(content);
      // Drafts may have been saved while this section was hidden.
      markUnsavedNotes(tree);
    } else if (!content && tree.childElementCount > 0) tree.replaceChildren();
    setHidden(head, content === null);
    setHidden(empty, content !== null);
    applySelection();
    syncTabindex(tree);
    if (hadFocus && !tree.contains(document.activeElement)) refocus();
  }

  function applySelection(): void {
    const id = selected.peek();
    for (const main of tree.querySelectorAll<HTMLElement>(".row")) {
      const on = main.parentElement?.dataset.id === id;
      const want = String(on);
      if (main.getAttribute("aria-selected") !== want) main.setAttribute("aria-selected", want);
    }
  }

  hooks.rerender = () => render();
  effect(() => {
    const model = sidebar.value;
    for (const slug of settleOverrides(model)) {
      const node = sections.get(slug);
      if (node) node.dataset.sig = "";
    }
    render();
    const id = selected.peek();
    if (model && id && !allRows(model).some((r) => r.id === id)) selected.value = null;
  });
  effect(() => {
    void activeProject.value;
    render();
  });
  effect(() => {
    void selected.value;
    applySelection();
  });
  effect(() => {
    void unsaved.value;
    markUnsavedNotes(tree);
  });

  const sectionFor = (node: HTMLElement): ProjectSection | null =>
    sectionOf(sidebar.peek(), node.closest<HTMLElement>(".project")?.dataset.id ?? null);
  const rowFor = (li: HTMLElement): Row | null => {
    const id = li.dataset.id;
    const model = sidebar.peek();
    if (!model || !id) return null;
    return allRows(model).find((r) => r.id === id) ?? null;
  };

  let lastKeyboardMenu: { item: HTMLElement; at: number } | null = null;

  async function openMenu(item: HTMLElement, at?: { x: number; y: number }): Promise<void> {
    const section = sectionFor(item);
    const li = item.closest<HTMLElement>(".row-item");
    const row = li ? rowFor(li) : null;
    if (!row) return;
    let entries: MenuEntry[];
    let onPick: (id: string) => void;
    if (row.kind === "note" && section) {
      entries = noteMenu();
      onPick = (id) => void runNoteAction(id, section, row);
    } else if (row.kind === "command" && section) {
      entries = commandMenu(row, { folderMissing: section.folderMissing });
      onPick = (id) => void runCommandAction(id, section, row);
    } else {
      entries = sessionMenu(row, {
        folderMissing: section?.folderMissing ?? false,
        orphan: section === null,
      });
      onPick = (id) => void runSessionAction(id, row);
    }
    try {
      await popup(entries, onPick, at);
    } catch (error) {
      showError(error);
    }
  }

  async function openAddMenu(button: HTMLElement): Promise<void> {
    const section = sectionFor(button);
    if (!section) return;
    const kind = button.dataset.kind;
    if (kind === "command") return void newCommand(section);
    if (kind === "terminal") return void newTerminal(section);
    if (kind === "note") return void newNote(section);
    await openAgentMenu(section);
  }

  tree.addEventListener("click", (event) => {
    const target = event.target as HTMLElement;
    const addButton = target.closest<HTMLElement>(".group-add");
    if (addButton) return void openAddMenu(addButton);
    const action = target.closest<HTMLElement>(".row-action");
    if (action) {
      const li = action.closest<HTMLElement>(".row-item");
      const row = li ? rowFor(li) : null;
      const section = sectionFor(action);
      if (!row || !section) return;
      return void (action.dataset.action === "stop" ? stopSession(row) : startCommand(section, row));
    }
    const main = target.closest<HTMLElement>(".row");
    if (main?.parentElement?.dataset.id) openRow(main.parentElement.dataset.id);
  });

  tree.addEventListener("contextmenu", (event) => {
    const item = (event.target as HTMLElement).closest<HTMLElement>('[role="treeitem"]');
    if (!item) return;
    event.preventDefault();
    // Some platforms also send `contextmenu` for the keys handled in tree-keys; skip that echo.
    if (lastKeyboardMenu && lastKeyboardMenu.item === item && Date.now() - lastKeyboardMenu.at < 500) return;
    // The context-menu key and Shift+F10 also arrive here, without a pointer position.
    const fromKeyboard = event.button === -1 || (event.clientX === 0 && event.clientY === 0);
    void openMenu(item, fromKeyboard ? anchorOf(item) : undefined);
  });

  attachTreeKeys(tree, {
    onMenu: (item) => {
      lastKeyboardMenu = { item, at: Date.now() };
      void openMenu(item, anchorOf(item));
    },
  });

  if (import.meta.env.DEV) {
    // Dev only: an idle sidebar should log zero mutations.
    let count = 0;
    new MutationObserver((records) => {
      count += records.length;
    }).observe(root, { subtree: true, childList: true, attributes: true, characterData: true });
    setInterval(() => {
      if (count > 0) console.debug(`[sidebar] ${count} DOM mutations in the last 10 s`);
      count = 0;
    }, 10_000);
  }
}

function anchorOf(item: HTMLElement): { x: number; y: number } {
  const box = item.getBoundingClientRect();
  return { x: box.left + 16, y: box.bottom };
}

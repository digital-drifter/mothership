import { effect } from "@preact/signals-core";
import { api, type ItemKind, type ProjectSection, type Row, type SidebarModel } from "../ipc";
import { unsaved } from "../notes/drafts";
import { banner, selected, sidebar } from "../state";
import {
  addProject,
  newAgent,
  newCommand,
  newCustomAgent,
  newNote,
  newTerminal,
  runCommandAction,
  runNoteAction,
  runProjectAction,
  runSessionAction,
  startCommand,
  stopSession,
} from "./actions";
import type Sortable from "sortablejs";
import { applyOverride, isDragging, makeSortable } from "./drag";
import { agentPlusMenu, commandMenu, type MenuEntry, noteMenu, popup, projectMenu, sessionMenu } from "./menus";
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

function foldedSlugs(): Set<string> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem("folded") ?? "[]");
    return new Set(Array.isArray(parsed) ? parsed.filter((s): s is string => typeof s === "string") : []);
  } catch {
    return new Set();
  }
}

function setFolded(slug: string, folded: boolean): void {
  const slugs = foldedSlugs();
  if (folded) slugs.add(slug);
  else slugs.delete(slug);
  try {
    localStorage.setItem("folded", JSON.stringify([...slugs]));
  } catch {
    // Storage unavailable: folding just isn't remembered.
  }
}

/** Unfolds a project (remembering it) and scrolls it into view. */
export function revealProject(slug: string): void {
  setFolded(slug, false);
  for (const node of document.querySelectorAll<HTMLDetailsElement>("details.project")) {
    if (node.dataset.id === slug) {
      node.open = true;
      node.scrollIntoView?.({ block: "nearest" });
    }
  }
}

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

function statusOf(row: Row): { cls: string; label: string } {
  if (row.busy) return { cls: "spinner", label: "Working" };
  switch (row.state.state) {
    case "running":
      return { cls: "dot running", label: "Running" };
    case "exited":
      return {
        cls: "dot exited",
        label: row.state.code === null ? "Exited" : `Exited (code ${row.state.code})`,
      };
    default:
      return { cls: "dot not-started", label: "Not started" };
  }
}

function makeRow(row: Row, withAction = true): HTMLElement {
  const li = el("li", "row-item");
  li.setAttribute("role", "none");
  const main = el("div", "row");
  main.setAttribute("role", "treeitem");
  main.setAttribute("tabindex", "-1");
  main.setAttribute("aria-selected", "false");
  if (row.kind !== "note") main.append(el("span", "status"));
  main.append(el("span", "row-name"), el("span", "row-detail"));
  li.append(main);
  if (row.kind === "command" && withAction) {
    const action = el("button", "row-action");
    action.type = "button";
    li.append(action);
  }
  return li;
}

/** Flags a note row whose text isn't on disk yet. */
function markUnsaved(main: HTMLElement): void {
  const id = main.parentElement?.dataset.id;
  const on = id !== undefined && unsaved.peek().has(id);
  main.classList.toggle("row-unsaved", on);
  if (on) main.setAttribute("aria-label", `${main.querySelector(".row-name")?.textContent ?? ""}, unsaved`);
  else main.removeAttribute("aria-label");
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
  const { cls, label } = statusOf(row);
  status.className = `status ${cls}`;
  status.setAttribute("role", "img");
  status.setAttribute("aria-label", label);
  status.title = label;
  detail.textContent = row.state.state === "exited" && !row.busy ? label : "";
  const action = li.querySelector<HTMLButtonElement>(".row-action");
  if (action) {
    const running = row.state.state === "running";
    const verb = running ? "Stop" : "Start";
    action.dataset.action = running ? "stop" : "start";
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

function makeProject(project: { slug: string }): HTMLElement {
  const details = el("details", "project");
  const sortables: Sortable[] = [];
  details.open = !foldedSlugs().has(project.slug);
  const summary = el("summary");
  summary.setAttribute("role", "treeitem");
  summary.setAttribute("tabindex", "-1");
  summary.setAttribute("aria-expanded", String(details.open));
  summary.append(el("span", "project-name"), el("span", "project-warning", "Folder missing"));
  details.append(summary);
  details.addEventListener("toggle", () => {
    summary.setAttribute("aria-expanded", String(details.open));
    setFolded(project.slug, !details.open);
  });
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
    details.append(section);
    sortables.push(
      makeSortable(
        list,
        project.slug,
        group.kind,
        (ids) => overrides.set(`${project.slug}:${group.kind}`, { ids, saved: false }),
        ({ ids, failed }) => {
        const key = `${project.slug}:${group.kind}`;
        if (ids && !failed) overrides.set(key, { ids, saved: true });
        else overrides.delete(key);
        if (failed) details.dataset.sig = "";
        hooks.rerender();
      },
      ),
    );
  }
  sortablesOf.set(details, sortables);
  return details;
}

function updateProject(details: HTMLElement, project: ProjectSection): void {
  const name = details.querySelector<HTMLElement>(".project-name");
  const warning = details.querySelector<HTMLElement>(".project-warning");
  const summary = details.querySelector<HTMLElement>("summary");
  if (name && name.textContent !== project.name) name.textContent = project.name;
  if (warning && warning.hidden === project.folderMissing) warning.hidden = !project.folderMissing;
  if (summary && summary.title !== project.path) summary.title = project.path;
  for (const group of GROUPS) {
    const list = details.querySelector<HTMLElement>(`.group-list[data-kind="${group.kind}"]`);
    if (!list) continue;
    const key = `${project.slug}:${group.kind}`;
    const { rows, settled } = applyOverride(project[group.key], overrides.get(key)?.ids);
    if (settled) overrides.delete(key);
    reconcileRows(list, rows, makeRow, updateRow);
  }
  // A project whose folder is missing can't start sessions.
  for (const button of details.querySelectorAll<HTMLButtonElement>(".group-add, .row-action")) {
    const disabled =
      project.folderMissing &&
      ((button.classList.contains("group-add") && button.dataset.kind !== "note") || button.dataset.action === "start");
    if (button.disabled !== disabled) button.disabled = disabled;
  }
}

const hooks: { rerender: () => void } = { rerender: () => undefined };

function showError(error: unknown): void {
  banner.value = { kind: "error", text: String(error) };
}

function allRows(model: SidebarModel): Row[] {
  return [...model.projects.flatMap((p) => [...p.agents, ...p.commands, ...p.terminals, ...p.notes]), ...model.other];
}

export function mountSidebar(root: HTMLElement): void {
  const tree = el("div", "sidebar-tree");
  tree.setAttribute("role", "tree");
  tree.setAttribute("aria-label", "Projects");
  const projectsBox = el("div", "projects");
  const empty = el("p", "sidebar-empty", "No projects yet");
  const otherBox = el("div", "other-sessions");
  otherBox.hidden = true;
  const otherList = el("ul", "group-list");
  otherList.setAttribute("role", "group");
  otherList.setAttribute("aria-label", "Other sessions");
  otherBox.append(el("h3", "group-title", "Other sessions"), otherList);
  tree.append(projectsBox, otherBox);

  const footer = el("div", "sidebar-footer");
  const add = el("button", "add-project", "Add Project…");
  add.type = "button";
  add.addEventListener("click", () => void addProject());
  footer.append(add);
  root.replaceChildren(tree, empty, footer);

  function render(): void {
    if (isDragging()) return;
    const model = sidebar.value;
    const projects = (model?.projects ?? []).map((p) => ({ ...p, id: p.slug }));
    const slugs = new Set(projects.map((p) => p.id));
    for (const child of Array.from(projectsBox.children) as HTMLElement[]) {
      if (!slugs.has(child.dataset.id ?? "")) {
        for (const sortable of sortablesOf.get(child) ?? []) sortable.destroy();
        sortablesOf.delete(child);
      }
    }
    reconcileRows(projectsBox, projects, (p) => makeProject(p), (node, p) => updateProject(node, p));
    const other = model?.other ?? [];
    reconcileRows(otherList, other, (r) => makeRow(r, false), updateRow);
    empty.hidden = projects.length > 0;
    otherBox.hidden = other.length === 0;
    applySelection();
    syncTabindex(tree);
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
      const node = Array.from(projectsBox.children).find((c) => (c as HTMLElement).dataset.id === slug);
      if (node) (node as HTMLElement).dataset.sig = "";
    }
    render();
    const id = selected.peek();
    if (model && id && !allRows(model).some((r) => r.id === id)) selected.value = null;
  });
  effect(() => {
    void selected.value;
    applySelection();
  });
  effect(() => {
    void unsaved.value;
    for (const main of tree.querySelectorAll<HTMLElement>('.row[data-kind="note"]')) markUnsaved(main);
  });

  const sectionFor = (node: HTMLElement): ProjectSection | null => {
    const slug = node.closest<HTMLElement>("details.project")?.dataset.id;
    return sidebar.peek()?.projects.find((p) => p.slug === slug) ?? null;
  };
  const rowFor = (li: HTMLElement): Row | null => {
    const id = li.dataset.id;
    const model = sidebar.peek();
    if (!model || !id) return null;
    return allRows(model).find((r) => r.id === id) ?? null;
  };

  let lastKeyboardMenu: { item: HTMLElement; at: number } | null = null;

  async function openMenu(item: HTMLElement, at?: { x: number; y: number }): Promise<void> {
    const section = sectionFor(item);
    let entries: MenuEntry[];
    let onPick: (id: string) => void;
    if (item.tagName === "SUMMARY") {
      if (!section) return;
      entries = projectMenu();
      onPick = (id) => void runProjectAction(id, section);
    } else {
      const li = item.closest<HTMLElement>(".row-item");
      const row = li ? rowFor(li) : null;
      if (!row) return;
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
    try {
      const { agents } = await api.getSettings();
      await popup(agentPlusMenu(agents), (id) => {
        if (id === "custom") void newCustomAgent(section);
        else {
          const agent = agents.find((a) => `agent:${a.id}` === id);
          if (agent) void newAgent(section, agent);
        }
      });
    } catch (error) {
      showError(error);
    }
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
    if (main?.parentElement?.dataset.id) selected.value = main.parentElement.dataset.id;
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
    }).observe(tree, { subtree: true, childList: true, attributes: true, characterData: true });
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

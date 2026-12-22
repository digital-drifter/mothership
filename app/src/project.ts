import { batch, effect } from "@preact/signals-core";
import type { ProjectSection, Row, SidebarModel } from "./ipc";
import { activeProject, focusRow, OTHER, selected, sidebar } from "./state";

const STORAGE_KEY = "activeProject";
const ROWS_KEY = "lastRows";

/** The last row selected in each project (or OTHER), so switching back restores it. */
const lastRow = new Map<string, string>();

export function rowsOf(project: ProjectSection): Row[] {
  return [...project.agents, ...project.commands, ...project.terminals, ...project.notes];
}

export function allRows(model: SidebarModel): Row[] {
  return [...model.projects.flatMap(rowsOf), ...model.other];
}

/** The slug of the project that holds the row, `OTHER` for an other session, else null. */
export function ownerOf(model: SidebarModel, rowId: string): string | null {
  const project = model.projects.find((p) => rowsOf(p).some((r) => r.id === rowId));
  if (project) return project.slug;
  return model.other.some((r) => r.id === rowId) ? OTHER : null;
}

export function sectionOf(model: SidebarModel | null, slug: string | null): ProjectSection | null {
  if (!model || !slug) return null;
  return model.projects.find((p) => p.slug === slug) ?? null;
}

/** Keeps the wanted project while it exists, else the first project, else null. */
export function resolveActive(model: SidebarModel, wanted: string | null): string | null {
  if (wanted === OTHER && model.other.length > 0) return OTHER;
  if (wanted && model.projects.some((p) => p.slug === wanted)) return wanted;
  return model.projects[0]?.slug ?? null;
}

function rowsIn(model: SidebarModel, slug: string | null): Row[] {
  if (slug === OTHER) return model.other;
  const section = sectionOf(model, slug);
  return section ? rowsOf(section) : [];
}

function store(slug: string | null): void {
  try {
    if (slug) localStorage.setItem(STORAGE_KEY, slug);
  } catch {
    // Storage is only a convenience; the choice still holds for this run.
  }
}

function stored(): string | null {
  try {
    return localStorage.getItem(STORAGE_KEY);
  } catch {
    return null;
  }
}

/** Records the row as the one last selected in its project, for this run and the next. */
function remember(model: SidebarModel, id: string): string | null {
  const owner = ownerOf(model, id);
  if (!owner || lastRow.get(owner) === id) return owner;
  lastRow.set(owner, id);
  try {
    localStorage.setItem(ROWS_KEY, JSON.stringify(Object.fromEntries(lastRow)));
  } catch {
    // Storage is only a convenience.
  }
  return owner;
}

function loadRemembered(): void {
  lastRow.clear();
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(ROWS_KEY) ?? "{}");
    if (typeof saved !== "object" || saved === null) return;
    for (const [slug, id] of Object.entries(saved)) if (typeof id === "string") lastRow.set(slug, id);
  } catch {
    // Unreadable or unavailable: nothing is remembered.
  }
}

/** Selects the row and gives the focus to its terminal or editor, once the sidebar lists it. */
export function openRow(id: string): void {
  batch(() => {
    focusRow.value = id;
    selected.value = id;
  });
}

/** Shows the project and gives the focus to the row that becomes selected in it. */
export function openProject(slug: string): void {
  setActiveProject(slug);
  focusRow.value = selected.peek();
}

/** Selects the row last selected in the project if it still exists, else its first row, else nothing. */
function selectIn(model: SidebarModel | null, slug: string | null): void {
  const rows = model ? rowsIn(model, slug) : [];
  const remembered = slug ? lastRow.get(slug) : undefined;
  const row = rows.find((r) => r.id === remembered) ?? rows[0];
  selected.value = row?.id ?? null;
}

export function setActiveProject(slug: string): void {
  // One batch, so no effect sees the new project with the old selection.
  batch(() => {
    activeProject.value = slug;
    selectIn(sidebar.value, slug);
  });
  store(slug);
}

/** Starts keeping `activeProject` valid and in step with `selected`; returns a function that stops it. */
export function followActiveProject(): () => void {
  loadRemembered();
  let first = true;
  /** The row to select again after a launch, until it is listed or something else is selected. */
  let restore: { slug: string; id: string } | null = null;
  const stopModel = effect(() => {
    const model = sidebar.value;
    if (!model) return;
    const current = activeProject.peek();
    const wanted = current ?? (first ? stored() : null);
    const resolved = resolveActive(model, wanted);
    if (first && resolved) {
      const id = lastRow.get(resolved);
      if (id) restore = { slug: resolved, id };
    }
    first = false;
    const chosen = selected.peek();
    // A row selected before the sidebar listed it has no owner until now.
    if (chosen) remember(model, chosen);
    if (chosen || (restore && restore.slug !== resolved)) restore = null;
    // Sessions are listed only once the daemon is connected, which can be a few models later.
    if (restore && ownerOf(model, restore.id) === restore.slug) {
      const { id } = restore;
      restore = null;
      activeProject.value = resolved;
      openRow(id);
      return;
    }
    if (resolved === current) return;
    activeProject.value = resolved;
    store(resolved);
    if (current !== null) selectIn(model, resolved);
  });
  const stopSelection = effect(() => {
    const id = selected.value;
    const model = sidebar.peek();
    if (!id || !model) return;
    const owner = remember(model, id);
    if (!owner) return;
    if (owner !== activeProject.peek()) {
      activeProject.value = owner;
      store(owner);
    }
  });
  return () => {
    stopModel();
    stopSelection();
  };
}

function wordsOf(name: string): string[][] {
  return name
    .split(/[\s._-]+/)
    .filter((word) => word !== "")
    .map((word) => Array.from(word.toLowerCase()));
}

/** A project's rail label: the initials of its first two words, or its first two letters. */
export function tileLabel(name: string): string {
  const [first, second] = wordsOf(name);
  if (!first) return "?";
  return (second ? [first[0], second[0]] : first.slice(0, 2)).join("");
}

/** The rail labels of all projects: one that is already taken moves on to a later letter. */
export function tileLabels(names: string[]): string[] {
  const taken = new Set<string>();
  return names.map((name) => {
    const [head, ...rest] = wordsOf(name).flat();
    const options = [tileLabel(name), ...rest.map((letter) => `${head}${letter}`)];
    const label = options.find((option) => !taken.has(option)) ?? options[0] ?? "?";
    taken.add(label);
    return label;
  });
}

/** Replaces a leading home folder with `~`. */
export function shortenHome(path: string, home: string | null): string {
  if (!home) return path;
  if (path === home) return "~";
  const next = path.charAt(home.length);
  return path.startsWith(home) && (next === "/" || next === "\\") ? `~${path.slice(home.length)}` : path;
}

export function runningCommandCount(section: ProjectSection): number {
  return section.commands.filter((r) => r.state.state === "running").length;
}

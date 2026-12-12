import { batch, effect } from "@preact/signals-core";
import type { ProjectSection, Row, SidebarModel } from "./ipc";
import { activeProject, OTHER, selected, sidebar } from "./state";

const STORAGE_KEY = "activeProject";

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
  lastRow.clear();
  let first = true;
  const stopModel = effect(() => {
    const model = sidebar.value;
    if (!model) return;
    const current = activeProject.peek();
    const wanted = current ?? (first ? stored() : null);
    first = false;
    const resolved = resolveActive(model, wanted);
    if (resolved === current) return;
    activeProject.value = resolved;
    store(resolved);
    if (current !== null) selectIn(model, resolved);
  });
  const stopSelection = effect(() => {
    const id = selected.value;
    const model = sidebar.peek();
    if (!id || !model) return;
    const owner = ownerOf(model, id);
    if (!owner) return;
    lastRow.set(owner, id);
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

/** The first two letters of a project name, lower case, for its rail tile. */
export function tileLabel(name: string): string {
  const letters = Array.from(name).filter((c) => c.trim() !== "");
  return letters.slice(0, 2).join("").toLowerCase() || "?";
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

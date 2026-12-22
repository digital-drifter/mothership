import { api, type ProjectSection, type Row, type SidebarModel } from "../ipc";
import { allRows, openProject, ownerOf, sectionOf } from "../project";
import {
  addProject,
  closeSession,
  deleteCommand,
  deleteNote,
  editCommand,
  newCommand,
  newNote,
  newTerminal,
  renameNote,
  renameProject,
  renameSession,
  restartSession,
  startCommand,
  stopSession,
} from "../sidebar/actions";
import { deckOpen, findOpen, OTHER, selected, sidebar } from "../state";

export interface PaletteEntry {
  /** Stable and unique: "run:<rowId>", "stop-all", "new-note", "go:<rowId>", … */
  id: string;
  section: "Actions" | "Go to";
  /** "Run", "Stop", "Restart", "New"; "" for Go to and for entries whose label says it all. */
  verb: string;
  label: string;
  /** Go to: the project name ("other" for other sessions); else "". */
  hint: string;
  /** Go to: the row, for its status mark. */
  row: Row | null;
  run: () => void | Promise<void>;
}

export interface PaletteDeps {
  openAgentMenu: (section: ProjectSection) => Promise<void>;
  /** Focuses the terminal or note editor that shows the selected row. */
  focusDetail: () => void;
}

/** The project as it is now, not as it was when the palette was built. */
function currentSection(slug: string): ProjectSection | null {
  return sectionOf(sidebar.peek(), slug);
}

function currentCommand(slug: string, rowId: string): { section: ProjectSection; row: Row } | null {
  const section = currentSection(slug);
  const row = section?.commands.find((r) => r.id === rowId);
  return section && row ? { section, row } : null;
}

/** An action on the project that does nothing once the project is gone. */
function onSection(slug: string, act: (section: ProjectSection) => Promise<void>): () => Promise<void> {
  return async () => {
    const section = currentSection(slug);
    if (section) await act(section);
  };
}

function action(id: string, verb: string, label: string, run: PaletteEntry["run"]): PaletteEntry {
  return { id, section: "Actions", verb, label, hint: "", row: null, run };
}

function isRunning(row: Row): boolean {
  return row.state.state === "running";
}

function projectActions(section: ProjectSection, deps: PaletteDeps): PaletteEntry[] {
  const slug = section.slug;
  const usable = !section.folderMissing;
  const entries: PaletteEntry[] = [];
  for (const command of section.commands) {
    const id = command.id;
    if (isRunning(command)) {
      entries.push(
        action(`stop:${id}`, "Stop", command.name, async () => {
          const found = currentCommand(slug, id);
          if (found) await stopSession(found.row);
        }),
      );
      if (usable) {
        entries.push(
          action(`restart:${id}`, "Restart", command.name, async () => {
            const found = currentCommand(slug, id);
            if (found) await restartSession(found.row);
          }),
        );
      }
    } else if (usable) {
      entries.push(
        action(`run:${id}`, "Run", command.name, async () => {
          const found = currentCommand(slug, id);
          if (found) await startCommand(found.section, found.row);
        }),
      );
    }
  }
  if (section.commands.some(isRunning)) {
    entries.push(
      action(
        "stop-all",
        "Stop",
        "all commands",
        onSection(slug, async (now) => {
          await Promise.all(now.commands.filter(isRunning).map((r) => stopSession(r)));
        }),
      ),
    );
  }
  if (usable) {
    entries.push(
      action("new-terminal", "New", "terminal", onSection(slug, newTerminal)),
      action("new-command", "New", "command…", onSection(slug, newCommand)),
    );
  }
  entries.push(action("new-note", "New", "note…", onSection(slug, newNote)));
  if (usable) {
    entries.push(action("new-agent", "New", "agent…", onSection(slug, deps.openAgentMenu)));
  }
  entries.push(
    action("processes", deckOpen.peek() ? "Hide" : "Show", "Processes", () => {
      deckOpen.value = !deckOpen.peek();
    }),
    action("rename-project", "Rename", "project…", onSection(slug, renameProject)),
  );
  return entries;
}

/** Actions on the selected row, beyond the run, stop and restart every command already has. */
function selectedActions(model: SidebarModel, id: string | null): PaletteEntry[] {
  const row = allRows(model).find((r) => r.id === id);
  if (!row) return [];
  const section = sectionOf(model, ownerOf(model, row.id));
  const on = (verb: string, act: (row: Row, section: ProjectSection | null) => Promise<void>): PaletteEntry =>
    action(`${verb.toLowerCase()}:${row.id}`, verb, row.name, async () => {
      const now = sidebar.peek();
      const found = now && allRows(now).find((r) => r.id === row.id);
      if (found) await act(found, sectionOf(now, ownerOf(now, row.id)));
    });
  const inProject =
    (act: (section: ProjectSection, row: Row) => Promise<void>) =>
    async (r: Row, s: ProjectSection | null): Promise<void> => {
      if (s) await act(s, r);
    };
  if (row.kind === "note") return [on("Rename", inProject(renameNote)), on("Delete", inProject(deleteNote))];
  const find = action("find", "Find", "in terminal…", () => {
    findOpen.value = true;
  });
  if (row.kind === "command" && section) {
    return [find, on("Edit", inProject(editCommand)), on("Delete", inProject(deleteCommand))];
  }
  return [
    find,
    on("Rename", renameSession),
    ...(row.kind !== "command" && !section?.folderMissing ? [on("Restart", restartSession)] : []),
    on("Close", closeSession),
  ];
}

function goToProject(section: ProjectSection): PaletteEntry {
  const slug = section.slug;
  return {
    id: `project:${slug}`,
    section: "Go to",
    verb: "",
    label: section.name,
    hint: "project",
    row: null,
    run: () => {
      if (currentSection(slug)) openProject(slug);
    },
  };
}

function goTo(model: SidebarModel, row: Row, deps: PaletteDeps): PaletteEntry {
  const owner = ownerOf(model, row.id);
  const hint = owner === OTHER ? "other" : (sectionOf(model, owner)?.name ?? "");
  return {
    id: `go:${row.id}`,
    section: "Go to",
    verb: "",
    label: row.name,
    hint,
    row,
    run: () => {
      const now = sidebar.peek();
      if (!now || !allRows(now).some((r) => r.id === row.id)) return;
      selected.value = row.id;
      deps.focusDetail();
    },
  };
}

/** The palette's entries: actions for the active project, then every project and row to go to. */
export function buildEntries(model: SidebarModel | null, active: string | null, deps: PaletteDeps): PaletteEntry[] {
  const section = sectionOf(model, active);
  const actions = [
    ...(section ? projectActions(section, deps) : []),
    ...(model ? selectedActions(model, selected.peek()) : []),
    action("add-project", "", "Add project…", addProject),
    action("settings", "", "Settings…", () => api.openSettings()),
  ];
  if (!model) return actions;
  return [...actions, ...model.projects.map(goToProject), ...allRows(model).map((r) => goTo(model, r, deps))];
}

function matchText(entry: PaletteEntry): string {
  return `${entry.verb} ${entry.label} ${entry.hint}`.trim().toLowerCase();
}

/** The entries whose visible text contains the query, ignoring case; all of them for a blank query. */
export function filterEntries(entries: PaletteEntry[], query: string): PaletteEntry[] {
  const wanted = query.trim().toLowerCase();
  if (!wanted) return entries;
  return entries.filter((e) => matchText(e).includes(wanted));
}

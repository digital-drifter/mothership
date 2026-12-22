import { effect } from "@preact/signals-core";
import { keepOnly } from "./notes/drafts";
import type { NotesView } from "./notes/view";
import { allRows } from "./project";
import { focusRow, selected, sidebar } from "./state";
import type { TerminalView } from "./terminal/view";

/**
 * Shows the selected row in the terminal or the note editor, and hides the other. Returns a
 * function that focuses whichever of the two is showing.
 */
export function followSelection(terminal: TerminalView, notes: NotesView): () => void {
  let showing: TerminalView | NotesView | null = null;
  effect(() => {
    const id = selected.value;
    const model = sidebar.value;
    const row = id && model ? (allRows(model).find((r) => r.id === id) ?? null) : null;
    const project = row?.kind === "note" ? model?.projects.find((p) => p.notes.some((n) => n.id === row.id)) : null;
    if (row && project) {
      showing = notes;
      terminal.hide();
      notes.show({ id: row.id, project: project.slug, name: row.name });
    } else if (row) {
      showing = terminal;
      notes.hide();
      terminal.show(row);
    } else {
      showing = null;
      notes.hide();
      terminal.hide();
    }
    // Read here so asking again for the row already shown focuses it too.
    if (row && focusRow.value === row.id) {
      focusRow.value = null;
      // With no program to type into, the focus stays on what was clicked.
      if (row.kind === "note" || row.state.state === "running") showing?.focus();
    }
  });
  return (): void => showing?.focus();
}

/** Drops the unsaved text of notes that left the sidebar (deleted, or their project removed). */
export function dropDraftsOfGoneNotes(): void {
  effect(() => {
    const model = sidebar.value;
    if (!model) return;
    keepOnly(new Set(model.projects.flatMap((p) => p.notes.map((n) => n.id))));
  });
}

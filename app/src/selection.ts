import { effect } from "@preact/signals-core";
import { keepOnly } from "./notes/drafts";
import type { NotesView } from "./notes/view";
import { allRows } from "./project";
import { focusNote, selected, sidebar } from "./state";
import type { TerminalView } from "./terminal/view";

/** Shows the selected row in the terminal or the note editor, and hides the other. */
export function followSelection(terminal: TerminalView, notes: NotesView): void {
  effect(() => {
    const id = selected.value;
    const model = sidebar.value;
    const row = id && model ? (allRows(model).find((r) => r.id === id) ?? null) : null;
    const project = row?.kind === "note" ? model?.projects.find((p) => p.notes.some((n) => n.id === row.id)) : null;
    if (row && project) {
      terminal.hide();
      notes.show({ id: row.id, project: project.slug, name: row.name });
      if (focusNote.peek() === row.id) {
        notes.focus();
        focusNote.value = null;
      }
    } else if (row) {
      notes.hide();
      terminal.show(row);
    } else {
      notes.hide();
      terminal.hide();
    }
  });
}

/** Drops the unsaved text of notes that left the sidebar (deleted, or their project removed). */
export function dropDraftsOfGoneNotes(): void {
  effect(() => {
    const model = sidebar.value;
    if (!model) return;
    keepOnly(new Set(model.projects.flatMap((p) => p.notes.map((n) => n.id))));
  });
}

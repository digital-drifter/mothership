import { api } from "../ipc";
import { banner } from "../state";
import { describe, draftOf, edit, flushAndReport, type NoteRef, retitle } from "./drafts";

export interface NotesView {
  show(note: NoteRef): void;
  hide(): void;
  focus(): void;
  dispose(): void;
}

/** The note editor: one textarea that shows whichever note is selected. */
export function mountNotes(root: HTMLElement): NotesView {
  const area = document.createElement("textarea");
  area.className = "note-editor";
  area.spellcheck = false;
  area.readOnly = true;
  root.classList.add("notes-root");
  root.hidden = true;
  root.replaceChildren(area);

  let shown: NoteRef | null = null;
  /** Bumped whenever the shown note changes, so a late load can tell it is stale. */
  let generation = 0;

  const onInput = (): void => {
    if (shown && !area.readOnly) edit(shown, area.value);
  };
  area.addEventListener("input", onInput);

  // Tab would move focus out of the editor and take the cursor with it; in a scratchpad it
  // indents. Shift+Tab is left alone so the keyboard can still leave the editor.
  const onKeyDown = (event: KeyboardEvent): void => {
    const plainTab =
      event.key === "Tab" && !event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey;
    if (!plainTab || area.readOnly || !shown) return;
    event.preventDefault();
    // execCommand keeps the edit in the undo history and fires `input` itself.
    if (typeof document.execCommand === "function" && document.execCommand("insertText", false, "\t")) return;
    area.setRangeText("\t", area.selectionStart, area.selectionEnd, "end");
    onInput();
  };
  area.addEventListener("keydown", onKeyDown);

  function load(note: NoteRef, mine: number): void {
    api.readNote(note.project, note.id).then(
      (text) => {
        if (mine !== generation) return;
        area.value = text;
        area.readOnly = false;
      },
      (error: unknown) => {
        if (mine !== generation) return;
        banner.value = { kind: "error", text: `Couldn't open ${note.name}: ${describe(error)}` };
      },
    );
  }

  return {
    show(note: NoteRef): void {
      root.hidden = false;
      if (shown?.id === note.id) {
        shown = note;
        area.setAttribute("aria-label", note.name);
        retitle(note);
        return;
      }
      void flushAndReport();
      shown = note;
      const mine = ++generation;
      area.setAttribute("aria-label", note.name);
      const draft = draftOf(note.id);
      if (draft !== undefined) {
        area.value = draft;
        area.readOnly = false;
        return;
      }
      area.value = "";
      area.readOnly = true;
      load(note, mine);
    },
    hide(): void {
      if (shown === null) return;
      void flushAndReport();
      root.hidden = true;
      shown = null;
      generation++;
      area.value = "";
      area.readOnly = true;
    },
    focus(): void {
      area.focus();
    },
    dispose(): void {
      area.removeEventListener("input", onInput);
      area.removeEventListener("keydown", onKeyDown);
      generation++;
      shown = null;
      root.replaceChildren();
      root.classList.remove("notes-root");
    },
  };
}

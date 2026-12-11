import { computed, type ReadonlySignal, signal } from "@preact/signals-core";
import { api } from "../ipc";
import { banner } from "../state";

export interface NoteRef {
  id: string;
  project: string;
  name: string;
}

export interface SaveFailure {
  id: string;
  name: string;
  error: string;
}

export const SAVE_DELAY_MS = 500;

interface Draft {
  note: NoteRef;
  text: string;
  timer: ReturnType<typeof setTimeout> | null;
  /** The save in progress, if any. */
  saving: Promise<void> | null;
}

/** Notes whose latest text is not on disk yet, by id. */
const drafts = new Map<string, Draft>();
const ids = signal<ReadonlySet<string>>(new Set());

/** Ids of notes whose latest text is not on disk yet. */
export const unsaved: ReadonlySignal<ReadonlySet<string>> = computed(() => ids.value);

function publish(): void {
  ids.value = new Set(drafts.keys());
}

function clearTimer(draft: Draft): void {
  if (draft.timer !== null) {
    clearTimeout(draft.timer);
    draft.timer = null;
  }
}

export function describe(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Saves a note's text; one save per note at a time. Rejects if the save failed. */
async function save(id: string): Promise<void> {
  const draft = drafts.get(id);
  if (!draft) return;
  if (draft.saving) {
    await draft.saving.catch(() => {});
    return save(id);
  }
  clearTimer(draft);
  const sent = draft.text;
  const saving = api.writeNote(draft.note.project, id, sent);
  draft.saving = saving;
  try {
    await saving;
  } finally {
    draft.saving = null;
  }
  // Still the current draft, and nothing newer typed meanwhile: it is on disk.
  if (drafts.get(id) === draft && draft.text === sent) {
    drafts.delete(id);
    publish();
  }
}

/** Records `text` as the note's latest text and (re)starts its save timer. */
export function edit(note: NoteRef, text: string): void {
  let draft = drafts.get(note.id);
  if (!draft) {
    draft = { note, text, timer: null, saving: null };
    drafts.set(note.id, draft);
  }
  draft.note = note;
  draft.text = text;
  clearTimer(draft);
  draft.timer = setTimeout(() => {
    draft.timer = null;
    save(note.id).catch((error: unknown) => {
      banner.value = {
        kind: "error",
        text: `Couldn't save ${draft.note.name}: ${describe(error)}`,
      };
    });
  }, SAVE_DELAY_MS);
  publish();
}

/** Makes later failure messages for a note's unsaved text use its current name. */
export function retitle(note: NoteRef): void {
  const draft = drafts.get(note.id);
  if (draft) draft.note = note;
}

/** The unsaved text of a note, if any. */
export function draftOf(id: string): string | undefined {
  return drafts.get(id)?.text;
}

/**
 * Saves every unsaved note now, including text typed while it runs. Resolves
 * with the notes whose save failed; each is attempted once per flush.
 */
export async function flush(): Promise<SaveFailure[]> {
  const failures = new Map<string, SaveFailure>();
  for (;;) {
    const pending = [...drafts.values()].map((d) => d.note).filter((note) => !failures.has(note.id));
    if (pending.length === 0) break;
    await Promise.all(
      pending.map(async (note): Promise<void> => {
        try {
          await save(note.id);
        } catch (error) {
          failures.set(note.id, { id: note.id, name: note.name, error: describe(error) });
        }
      }),
    );
  }
  return [...failures.values()];
}

/** `flush`, with any failures put in the banner, one line each. */
export async function flushAndReport(): Promise<void> {
  const failures = await flush();
  if (failures.length > 0) {
    banner.value = {
      kind: "error",
      text: failures.map((f) => `Couldn't save ${f.name}: ${f.error}`).join("\n"),
    };
  }
}

/** Forgets a note's unsaved text and timer (it was deleted). */
export function discard(id: string): void {
  const draft = drafts.get(id);
  if (!draft) return;
  clearTimer(draft);
  drafts.delete(id);
  publish();
}

/** Forgets the unsaved text of every note not in `ids` (its project or the note is gone). */
export function keepOnly(ids: ReadonlySet<string>): void {
  for (const id of [...drafts.keys()]) {
    if (!ids.has(id)) discard(id);
  }
}

/** Test hook: forgets everything. */
export function resetDrafts(): void {
  for (const draft of drafts.values()) clearTimer(draft);
  drafts.clear();
  publish();
}

import Sortable from "sortablejs";
import { api, type ItemKind } from "../ipc";
import { banner } from "../state";

let dragging = 0;

/** True while a drag is in progress; the sidebar holds updates until it ends. */
export function isDragging(): boolean {
  return dragging > 0;
}

/**
 * Applies a locally kept drop order to the rows of a group. `settled` is true once the model's
 * own order matches the override, which is then no longer needed.
 */
export function applyOverride<T extends { id: string }>(
  rows: T[],
  override: string[] | undefined,
): { rows: T[]; settled: boolean } {
  if (!override) return { rows, settled: true };
  if (rows.length === override.length && rows.every((r, i) => r.id === override[i])) {
    return { rows, settled: true };
  }
  // A different set of rows means the model moved on; the override no longer applies.
  if (rows.length !== override.length || rows.some((r) => !override.includes(r.id))) {
    return { rows, settled: true };
  }
  const rank = (id: string): number => {
    const at = override.indexOf(id);
    return at === -1 ? Number.MAX_SAFE_INTEGER : at;
  };
  return { rows: [...rows].sort((a, b) => rank(a.id) - rank(b.id)), settled: false };
}

export function orderFromList(list: HTMLElement): string[] {
  return Array.from(list.children).flatMap((c) => {
    const id = (c as HTMLElement).dataset.id;
    return id ? [id] : [];
  });
}

/**
 * Makes the rows of one group sortable. Each list has its own group name and
 * refuses foreign items, so rows can't leave their group or project.
 * `done(failed)` runs after the reorder was sent, so the sidebar can catch up.
 */
export function makeSortable(
  list: HTMLElement,
  project: string,
  kind: ItemKind,
  dropped: (ids: string[]) => void,
  done: (result: { ids: string[] | null; failed: boolean }) => void,
): Sortable {
  return Sortable.create(list, {
    animation: 120,
    handle: ".row",
    draggable: ".row-item",
    group: { name: `${project}:${kind}`, pull: false, put: false },
    onStart: () => {
      dragging++;
    },
    onEnd: (event) => {
      dragging = Math.max(0, dragging - 1);
      if (event.oldIndex === event.newIndex) {
        done({ ids: null, failed: false });
        return;
      }
      const ids = orderFromList(list);
      dropped(ids);
      api.reorder(project, kind, ids).then(
        () => done({ ids, failed: false }),
        (error) => {
          banner.value = { kind: "error", text: String(error) };
          done({ ids, failed: true });
        },
      );
    },
  });
}

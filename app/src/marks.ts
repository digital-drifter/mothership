import { effect } from "@preact/signals-core";
import type { ProjectSection, Row } from "./ipc";
import { allRows } from "./project";
import { attention, selected, sidebar, stopping } from "./state";

/**
 * How long an agent must have been working before going quiet counts as waiting for the user.
 * Opening or resizing an agent makes it redraw, which looks like a few seconds of work.
 */
export const MIN_BUSY_MS = 5000;

/** The row with what only the UI knows about it. Reads the signals, so effects follow them. */
export function markRow(row: Row): Row {
  const running = row.state.state === "running";
  if (running && stopping.value.has(row.id)) return { ...row, stopping: true };
  if (running && attention.value.has(row.id)) return { ...row, attention: true };
  return row;
}

export function markSection(section: ProjectSection): ProjectSection {
  return {
    ...section,
    agents: section.agents.map(markRow),
    commands: section.commands.map(markRow),
    terminals: section.terminals.map(markRow),
  };
}

function without(ids: ReadonlySet<string>, id: string): ReadonlySet<string> {
  const next = new Set(ids);
  next.delete(id);
  return next;
}

export function setStopping(id: string, on: boolean): void {
  stopping.value = on ? new Set([...stopping.peek(), id]) : without(stopping.peek(), id);
}

/**
 * Marks agents that finished working while the user was looking elsewhere, until they are looked
 * at or start working again. Returns a function that stops it.
 */
export function followAttention(now: () => number = Date.now): () => void {
  const busySince = new Map<string, number>();
  const inView = (id: string): boolean => selected.peek() === id && document.hasFocus();

  const stopModel = effect(() => {
    const model = sidebar.value;
    if (!model) return;
    const before = attention.peek();
    const next = new Set<string>();
    const agents = allRows(model).filter((r) => r.kind === "agent" && r.state.state === "running");
    for (const { id, busy } of agents) {
      const since = busySince.get(id);
      if (busy) {
        if (since === undefined) busySince.set(id, now());
        continue;
      }
      busySince.delete(id);
      const finished = since !== undefined && now() - since >= MIN_BUSY_MS;
      if ((finished || before.has(id)) && !inView(id)) next.add(id);
    }
    const live = new Set(agents.map((r) => r.id));
    for (const id of [...busySince.keys()]) if (!live.has(id)) busySince.delete(id);
    if (next.size !== before.size || [...next].some((id) => !before.has(id))) attention.value = next;
  });

  const look = (): void => {
    const id = selected.peek();
    if (id && inView(id) && attention.peek().has(id)) attention.value = without(attention.peek(), id);
  };
  const stopSelection = effect(() => {
    void selected.value;
    look();
  });
  window.addEventListener("focus", look);
  return (): void => {
    stopModel();
    stopSelection();
    window.removeEventListener("focus", look);
  };
}

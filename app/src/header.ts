import { effect } from "@preact/signals-core";
import type { SidebarModel } from "./ipc";
import { isMac, paletteShortcut } from "./platform";
import { allRows, ownerOf, runningCommandCount, sectionOf } from "./project";
import { activeProject, deckOpen, OTHER, paletteOpen, selected, sidebar } from "./state";

/** What the header shows: the selected row and where it lives, else the active project's name. */
export function headerText(
  model: SidebarModel | null,
  selectedId: string | null,
  active: string | null,
): { name: string; context: string } {
  if (model && selectedId) {
    const row = allRows(model).find((r) => r.id === selectedId);
    const owner = ownerOf(model, selectedId);
    if (row && owner) {
      const place = owner === OTHER ? "other" : (sectionOf(model, owner)?.name ?? "");
      return { name: row.name, context: place ? `${row.kind} · ${place}` : row.kind };
    }
  }
  return { name: sectionOf(model, active)?.name ?? "", context: "" };
}

function span(className: string, dragRegion: boolean): HTMLSpanElement {
  const el = document.createElement("span");
  el.className = className;
  if (dragRegion) el.setAttribute("data-tauri-drag-region", "");
  return el;
}

function button(className: string): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = className;
  return el;
}

/** Fills the header; on macOS (`mac`) its text is part of the window drag region. */
export function mountHeader(root: HTMLElement, mac: boolean = isMac(navigator.userAgent)): void {
  const name = span("header-name", mac);
  const context = span("header-context", mac);

  const shortcut = paletteShortcut(mac);
  const actions = button("header-actions");
  const actionsLabel = document.createElement("span");
  actionsLabel.textContent = "Actions";
  const keys = document.createElement("span");
  keys.className = "header-keys";
  keys.setAttribute("aria-hidden", "true");
  keys.textContent = shortcut.label;
  actions.setAttribute("aria-label", `Actions, ${shortcut.label}`);
  actions.append(actionsLabel, keys);
  actions.addEventListener("click", () => {
    paletteOpen.value = true;
  });

  const processes = button("header-processes");
  const processesLabel = document.createElement("span");
  processesLabel.textContent = "Processes";
  const count = document.createElement("span");
  count.className = "header-count";
  processes.append(processesLabel, count);
  processes.addEventListener("click", () => {
    deckOpen.value = !deckOpen.value;
  });

  const buttons = document.createElement("div");
  buttons.className = "header-buttons";
  buttons.append(actions, processes);
  root.append(name, context, buttons);

  effect(() => {
    const text = headerText(sidebar.value, selected.value, activeProject.value);
    name.textContent = text.name;
    context.textContent = text.context;
  });

  effect(() => {
    const section = sectionOf(sidebar.value, activeProject.value);
    processes.hidden = !section;
    processes.setAttribute("aria-pressed", String(deckOpen.value));
    const running = section ? runningCommandCount(section) : 0;
    count.textContent = running > 0 ? String(running) : "";
    processes.setAttribute("aria-label", running > 0 ? `Processes, ${running} running` : "Processes");
    const dot = processes.querySelector(".status");
    if (running > 0 && !dot) {
      const mark = document.createElement("span");
      mark.className = "status dot running";
      mark.setAttribute("aria-hidden", "true");
      processes.insertBefore(mark, count);
    } else if (running === 0) {
      dot?.remove();
    }
  });
}

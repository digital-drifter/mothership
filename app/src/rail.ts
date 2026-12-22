import { effect } from "@preact/signals-core";
import { openProject, rowsOf, sectionOf, tileLabels } from "./project";
import { addProject, runningSessionCount, runProjectAction } from "./sidebar/actions";
import { popup, projectMenu } from "./sidebar/menus";
import { reconcileRows } from "./sidebar/render";
import { activeProject, attention, banner, OTHER, sidebar } from "./state";

interface TileInfo {
  id: string;
  name: string;
  label: string;
  waiting: boolean;
  running: boolean;
  folderMissing: boolean;
}

function mark(className: string): HTMLElement {
  const span = document.createElement("span");
  span.className = className;
  span.setAttribute("aria-hidden", "true");
  return span;
}

function button(className: string, label: string, text: string): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = className;
  el.setAttribute("aria-label", label);
  el.title = label;
  const span = document.createElement("span");
  span.className = "rail-label";
  span.setAttribute("aria-hidden", "true");
  span.textContent = text;
  el.append(span);
  return el;
}

function makeTile(): HTMLElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = "rail-tile";
  const label = document.createElement("span");
  label.className = "rail-label";
  label.setAttribute("aria-hidden", "true");
  el.append(label);
  return el;
}

function updateTile(el: HTMLElement, info: TileInfo): void {
  const status = info.folderMissing
    ? "folder missing"
    : info.waiting
      ? "waiting for you"
      : info.running
        ? "running"
        : "";
  const name = status ? `${info.name}, ${status}` : info.name;
  el.setAttribute("aria-label", name);
  el.title = name;
  const label = el.querySelector(".rail-label");
  if (label) label.textContent = info.label;
  el.querySelector(".rail-dot, .rail-waiting, .rail-warning")?.remove();
  if (info.folderMissing) el.append(mark("rail-warning"));
  else if (info.waiting) el.append(mark("rail-waiting"));
  else if (info.running) el.append(mark("rail-dot"));
}

function setCurrent(el: Element, current: boolean): void {
  if (current && el.getAttribute("aria-current") !== "true") el.setAttribute("aria-current", "true");
  else if (!current && el.hasAttribute("aria-current")) el.removeAttribute("aria-current");
}

/** Appends the project rail (a tile per project, add, and other sessions) into `root`. */
export function mountRail(root: HTMLElement): void {
  const tiles = document.createElement("div");
  tiles.className = "rail-tiles";
  const add = button("rail-add", "Add project", "+");
  root.append(tiles, add);
  let other: HTMLButtonElement | null = null;

  const buttons = (): HTMLElement[] => Array.from(root.querySelectorAll<HTMLElement>("button"));

  effect(() => {
    const model = sidebar.value;
    const waiting = attention.value;
    const labels = tileLabels((model?.projects ?? []).map((p) => p.name));
    const infos: TileInfo[] = (model?.projects ?? []).map((p, index) => ({
      id: p.slug,
      name: p.name,
      label: labels[index] ?? "?",
      waiting: rowsOf(p).some((r) => waiting.has(r.id)),
      running: runningSessionCount(p) > 0,
      folderMissing: p.folderMissing,
    }));
    reconcileRows(tiles, infos, makeTile, updateTile);
    const hasOther = (model?.other.length ?? 0) > 0;
    if (hasOther && !other) {
      other = button("rail-other", "Other sessions", "⋯");
      root.append(other);
    } else if (!hasOther && other) {
      other.remove();
      other = null;
    }
  });

  effect(() => {
    const active = activeProject.value;
    // Re-run when the tiles change as well, since new tiles start unmarked.
    void sidebar.value;
    for (const el of tiles.children) setCurrent(el, (el as HTMLElement).dataset.id === active);
    if (other) setCurrent(other, active === OTHER);
  });

  add.addEventListener("click", () => void addProject());
  root.addEventListener("click", (event) => {
    const target = (event.target as HTMLElement).closest<HTMLElement>("button");
    if (!target || !root.contains(target)) return;
    if (target.classList.contains("rail-other")) openProject(OTHER);
    else if (target.classList.contains("rail-tile") && target.dataset.id) openProject(target.dataset.id);
  });

  let lastKeyboardMenu: { item: HTMLElement; at: number } | null = null;

  async function openMenu(item: HTMLElement, at?: { x: number; y: number }): Promise<void> {
    const section = sectionOf(sidebar.peek(), item.dataset.id ?? null);
    if (!section) return;
    try {
      await popup(projectMenu(), (id) => void runProjectAction(id, section), at);
    } catch (error) {
      banner.value = { kind: "error", text: String(error) };
    }
  }

  function anchorOf(item: HTMLElement): { x: number; y: number } {
    const box = item.getBoundingClientRect();
    return { x: box.right, y: box.top };
  }

  root.addEventListener("contextmenu", (event) => {
    const item = (event.target as HTMLElement).closest<HTMLElement>("button.rail-tile");
    if (!item) return;
    event.preventDefault();
    // Some platforms also send `contextmenu` for the keys handled below; skip that echo.
    if (lastKeyboardMenu && lastKeyboardMenu.item === item && Date.now() - lastKeyboardMenu.at < 500) return;
    const fromKeyboard = event.button === -1 || (event.clientX === 0 && event.clientY === 0);
    void openMenu(item, fromKeyboard ? anchorOf(item) : undefined);
  });

  root.addEventListener("keydown", (event) => {
    const item = (event.target as HTMLElement).closest<HTMLElement>("button");
    if (!item) return;
    if ((event.key === "F10" && event.shiftKey) || event.key === "ContextMenu") {
      if (!item.classList.contains("rail-tile")) return;
      event.preventDefault();
      lastKeyboardMenu = { item, at: Date.now() };
      void openMenu(item, anchorOf(item));
      return;
    }
    const step = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    const all = buttons();
    const next = all[all.indexOf(item) + step];
    if (!next) return;
    event.preventDefault();
    next.focus();
  });
}

import { effect } from "@preact/signals-core";
import type { ProjectSection, Row } from "./ipc";
import { sectionOf } from "./project";
import { reconcileRows } from "./sidebar/render";
import { startCommand, stopSession } from "./sidebar/actions";
import { setStatus, statusMark, statusOf } from "./status";
import { activeProject, deckOpen, selected, sidebar } from "./state";

const STORAGE_KEY = "deckOpen";

/** The project's commands, split into running and not running, in model order. */
export function deckLists(section: ProjectSection): { running: Row[]; idle: Row[] } {
  return {
    running: section.commands.filter((r) => r.state.state === "running"),
    idle: section.commands.filter((r) => r.state.state !== "running"),
  };
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function button(className: string, text: string): HTMLButtonElement {
  const b = el("button", className, text);
  b.type = "button";
  return b;
}

function restoreOpen(): void {
  try {
    if (localStorage.getItem(STORAGE_KEY) === "true") deckOpen.value = true;
  } catch {
    // Storage is only a convenience.
  }
}

function storeOpen(open: boolean): void {
  try {
    localStorage.setItem(STORAGE_KEY, String(open));
  } catch {
    // Storage is only a convenience.
  }
}

function setText(node: HTMLElement, text: string): void {
  if (node.textContent !== text) node.textContent = text;
}

/** The Processes slideout: the active project's commands, running ones as cards. */
export function mountDeck(root: HTMLElement): void {
  restoreOpen();
  root.setAttribute("aria-label", "Processes");

  let section: ProjectSection | null = null;
  const rowById = (id: string | undefined): Row | undefined =>
    section?.commands.find((r) => r.id === id);

  const runningLabel = el("span", "deck-label", "Running");
  const stopAll = button("deck-stop-all", "Stop all");
  const close = button("deck-close", "Close");
  close.setAttribute("aria-label", "Close Processes");
  const top = el("div", "deck-top");
  top.append(runningLabel, stopAll, close);

  const runningList = el("div", "deck-running");
  const idleLabel = el("span", "deck-label", "Not running");
  const idleList = el("div", "deck-idle");
  const empty = el("p", "deck-empty", "No commands in this project.");
  root.replaceChildren(top, runningList, idleLabel, idleList, empty);

  const select = (id: string | undefined): void => {
    if (id) selected.value = id;
  };

  function makeCard(r: Row): HTMLElement {
    const card = el("div", "deck-card");
    const head = el("div", "deck-card-head");
    const name = button("deck-card-name", r.name);
    name.addEventListener("click", () => select(card.dataset.id));
    const stop = button("deck-card-stop", "■");
    stop.addEventListener("click", () => {
      const row = rowById(card.dataset.id);
      if (row) void stopSession(row);
    });
    head.append(statusMark(r), name, stop);
    card.append(head);
    return card;
  }

  function updateCard(card: HTMLElement, r: Row): void {
    setStatus(card.querySelector<HTMLElement>(".status")!, r);
    setText(card.querySelector<HTMLElement>(".deck-card-name")!, r.name);
    card.querySelector(".deck-card-stop")!.setAttribute("aria-label", `Stop ${r.name}`);
  }

  function makeIdle(r: Row): HTMLElement {
    const item = el("div", "deck-item");
    const name = button("deck-card-name", r.name);
    name.addEventListener("click", () => select(item.dataset.id));
    const detail = el("span", "deck-detail");
    const run = button("deck-run", "Run");
    run.addEventListener("click", () => {
      const row = rowById(item.dataset.id);
      if (section && row) void startCommand(section, row);
    });
    item.append(statusMark(r), name, detail, run);
    return item;
  }

  function updateIdle(item: HTMLElement, r: Row): void {
    setStatus(item.querySelector<HTMLElement>(".status")!, r);
    setText(item.querySelector<HTMLElement>(".deck-card-name")!, r.name);
    setText(item.querySelector<HTMLElement>(".deck-detail")!, r.state.state === "exited" ? statusOf(r).label : "");
    item.querySelector(".deck-run")!.setAttribute("aria-label", `Run ${r.name}`);
  }

  stopAll.addEventListener("click", () => {
    if (section) for (const r of deckLists(section).running) void stopSession(r);
  });
  close.addEventListener("click", () => {
    deckOpen.value = false;
  });
  root.addEventListener("keydown", (event) => {
    if (event.key === "Escape") deckOpen.value = false;
  });

  effect(() => storeOpen(deckOpen.value));

  /** The first control a keyboard user can reach: a hidden or disabled one is skipped. */
  const firstControl = (): HTMLButtonElement | undefined =>
    Array.from(root.querySelectorAll<HTMLButtonElement>("button")).find(
      (b) => !b.disabled && !b.closest("[hidden]"),
    );

  // A restored open state is not a toggle: only a later change moves the focus.
  let wasOpen = deckOpen.peek();
  effect(() => {
    section = sectionOf(sidebar.value, activeProject.value);
    const open = deckOpen.value;
    const toggled = open !== wasOpen;
    wasOpen = open;
    // Checked before `inert` is set, which would drop the focus.
    if (toggled && !open && root.contains(document.activeElement)) {
      document.querySelector<HTMLElement>(".header-processes")?.focus();
    }
    const shown = open && section !== null;
    root.classList.toggle("open", shown);
    root.toggleAttribute("inert", !shown);
    if (!section) return;

    const { running, idle } = deckLists(section);
    reconcileRows(runningList, running, makeCard, updateCard);
    reconcileRows(idleList, idle, makeIdle, updateIdle);
    const folderMissing = section.folderMissing;
    for (const run of idleList.querySelectorAll<HTMLButtonElement>(".deck-run")) {
      if (run.disabled !== folderMissing) run.disabled = folderMissing;
    }
    const none = running.length === 0 && idle.length === 0;
    runningLabel.hidden = running.length === 0;
    stopAll.hidden = running.length === 0;
    runningList.hidden = running.length === 0;
    idleLabel.hidden = idle.length === 0;
    idleList.hidden = idle.length === 0;
    empty.hidden = !none;
    // The deck is reachable from a terminal, which keeps Tab, only by moving the focus here.
    if (toggled && shown) firstControl()?.focus({ preventScroll: true });
  });
}

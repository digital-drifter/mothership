import { effect } from "@preact/signals-core";
import { type ISearchOptions, SearchAddon } from "@xterm/addon-search";
import type { Terminal } from "@xterm/xterm";
import { findShortcut, isMac } from "../platform";
import { findOpen } from "../state";

const DECORATIONS: ISearchOptions["decorations"] = {
  matchBackground: "#f2d68a",
  matchOverviewRuler: "#c79a2b",
  activeMatchBackground: "#f0a03c",
  activeMatchColorOverviewRuler: "#d9731a",
};

function button(label: string, text: string, onClick: () => void): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.textContent = text;
  b.title = label;
  b.setAttribute("aria-label", label);
  b.addEventListener("click", onClick);
  return b;
}

/**
 * The find bar over the terminal, shown while `findOpen`. `available` says whether a terminal is
 * showing; without one the shortcut does nothing. Returns a function that removes it.
 */
export function mountFind(root: HTMLElement, term: Terminal, available: () => boolean): () => void {
  const search = new SearchAddon();
  term.loadAddon(search);
  const shortcut = findShortcut(isMac(navigator.userAgent));

  const bar = document.createElement("div");
  bar.className = "term-find";
  bar.setAttribute("role", "search");
  bar.hidden = true;
  const input = document.createElement("input");
  input.type = "text";
  input.spellcheck = false;
  input.placeholder = "Find";
  input.setAttribute("aria-label", "Find in terminal");
  const count = document.createElement("span");
  count.className = "term-find-count";
  count.setAttribute("role", "status");

  const find = (back: boolean, incremental = false): void => {
    if (!input.value) {
      search.clearDecorations();
      count.textContent = "";
      return;
    }
    const options = { decorations: DECORATIONS, incremental };
    if (back) search.findPrevious(input.value, options);
    else search.findNext(input.value, options);
  };
  search.onDidChangeResults(({ resultIndex, resultCount }) => {
    if (!input.value) return;
    if (resultCount === 0) count.textContent = "No results";
    // The index is -1 when there are too many matches to number.
    else count.textContent = resultIndex >= 0 ? `${resultIndex + 1} of ${resultCount}` : `${resultCount}+`;
  });
  const close = (): void => {
    findOpen.value = false;
  };
  bar.append(
    input,
    count,
    button("Previous match", "↑", () => find(true)),
    button("Next match", "↓", () => find(false)),
    button("Close find", "×", close),
  );
  root.append(bar);

  input.addEventListener("input", () => find(false, true));
  bar.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    if (event.key === "Escape") close();
    else if (event.key === "Enter" && event.target === input) find(event.shiftKey);
    else return;
    event.preventDefault();
  });

  const stop = effect(() => {
    const open = findOpen.value;
    if (open === !bar.hidden) return;
    bar.hidden = !open;
    if (open) {
      input.focus();
      input.select();
      find(false, true);
    } else {
      search.clearDecorations();
      if (available()) term.focus();
    }
  });

  const onKey = (event: KeyboardEvent): void => {
    if (!shortcut.matches(event) || !available() || document.querySelector("dialog[open]")) return;
    event.preventDefault();
    event.stopPropagation();
    if (findOpen.peek()) {
      input.focus();
      input.select();
    } else findOpen.value = true;
  };
  window.addEventListener("keydown", onKey, { capture: true });
  return (): void => {
    stop();
    window.removeEventListener("keydown", onKey, { capture: true });
  };
}

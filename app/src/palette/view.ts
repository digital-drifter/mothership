import { effect } from "@preact/signals-core";
import { isMac, paletteShortcut } from "../platform";
import { activeProject, banner, paletteOpen, sidebar } from "../state";
import { statusMark } from "../status";
import { buildEntries, filterEntries, type PaletteDeps, type PaletteEntry } from "./entries";

const SECTIONS: PaletteEntry["section"][] = ["Actions", "Go to"];
const LIST_ID = "palette-list";

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.className = className;
  return node;
}

function optionId(index: number): string {
  return `palette-option-${index}`;
}

function makeOption(entry: PaletteEntry, index: number): HTMLElement {
  const option = el("div", "palette-option");
  option.id = optionId(index);
  option.setAttribute("role", "option");
  option.dataset.index = String(index);
  const verb = el("span", "palette-verb");
  if (entry.row) verb.append(statusMark(entry.row));
  else verb.textContent = entry.verb;
  const label = el("span", "palette-label");
  label.textContent = entry.label;
  option.append(verb, label);
  if (entry.hint) {
    const hint = el("span", "palette-hint");
    hint.textContent = entry.hint;
    option.append(hint);
  }
  return option;
}

function footer(): HTMLElement {
  const node = el("div", "palette-footer");
  const hints: [string, string][] = [
    ["↑↓", "navigate"],
    ["↵", "execute"],
    ["esc", "close"],
  ];
  for (const [keys, text] of hints) {
    const hint = el("span", "palette-key-hint");
    const kbd = el("kbd", "palette-kbd");
    kbd.textContent = keys;
    hint.append(kbd, ` ${text}`);
    node.append(hint);
  }
  node.setAttribute("aria-hidden", "true");
  return node;
}

/** Mounts the action palette's dialog in `root` and listens for its shortcut on the window. */
export function mountPalette(root: HTMLElement, deps: PaletteDeps): void {
  const shortcut = paletteShortcut(isMac(navigator.userAgent));

  const dialog = el("dialog", "palette");
  dialog.setAttribute("aria-label", "Actions");
  const inputRow = el("div", "palette-input-row");
  const input = el("input", "palette-input");
  input.type = "text";
  input.spellcheck = false;
  input.autocomplete = "off";
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-expanded", "true");
  input.setAttribute("aria-controls", LIST_ID);
  input.setAttribute("aria-autocomplete", "list");
  input.setAttribute("aria-label", "Actions");
  input.placeholder = "Type an action or a name…";
  inputRow.append(input);
  const list = el("div", "palette-list");
  list.id = LIST_ID;
  list.setAttribute("role", "listbox");
  list.setAttribute("aria-label", "Actions");
  const empty = el("div", "palette-empty");
  empty.textContent = "No matches";
  empty.hidden = true;
  dialog.append(inputRow, list, empty, footer());
  root.append(dialog);

  let entries: PaletteEntry[] = [];
  let shown: PaletteEntry[] = [];
  let highlight = 0;
  let wasOpen = false;
  let returnFocus: Element | null = null;

  /** Marks the highlighted option; scrolls it into view only when asked (not on a model update). */
  function showHighlight(scroll: boolean): void {
    let current: HTMLElement | null = null;
    for (const option of list.querySelectorAll<HTMLElement>('[role="option"]')) {
      const on = Number(option.dataset.index) === highlight;
      option.setAttribute("aria-selected", String(on));
      if (on) current = option;
    }
    if (current) {
      input.setAttribute("aria-activedescendant", current.id);
      if (scroll) current.scrollIntoView?.({ block: "nearest" });
    } else {
      input.removeAttribute("aria-activedescendant");
    }
  }

  /**
   * Filters and redraws. With `reset` (palette opened, query typed) the first entry is highlighted;
   * otherwise (the model changed) the highlighted entry stays if it is still shown, else the
   * highlight is clamped into the list.
   */
  function refresh(reset: boolean): void {
    const before = shown[highlight]?.id;
    shown = filterEntries(entries, input.value);
    if (reset) {
      highlight = 0;
    } else {
      const kept = shown.findIndex((e) => e.id === before);
      highlight = kept >= 0 ? kept : Math.max(0, Math.min(highlight, shown.length - 1));
    }
    const groups: HTMLElement[] = [];
    for (const section of SECTIONS) {
      const inSection = shown.filter((e) => e.section === section);
      if (inSection.length === 0) continue;
      const group = el("div", "palette-group");
      group.setAttribute("role", "group");
      const heading = el("div", "palette-heading");
      heading.id = `palette-heading-${groups.length}`;
      heading.setAttribute("role", "presentation");
      heading.textContent = section;
      group.setAttribute("aria-labelledby", heading.id);
      group.append(heading, ...inSection.map((e) => makeOption(e, shown.indexOf(e))));
      groups.push(group);
    }
    list.replaceChildren(...groups);
    empty.hidden = shown.length > 0;
    showHighlight(reset || shown[highlight]?.id !== before);
  }

  function move(by: number): void {
    if (shown.length === 0) return;
    highlight = (highlight + by + shown.length) % shown.length;
    showHighlight(true);
  }

  function choose(entry: PaletteEntry | undefined): void {
    if (!entry) return;
    paletteOpen.value = false;
    Promise.resolve()
      .then(entry.run)
      .catch((error: unknown) => {
        banner.value = { kind: "error", text: String(error) };
      });
  }

  function close(): void {
    paletteOpen.value = false;
  }

  effect(() => {
    const open = paletteOpen.value;
    const model = sidebar.value;
    const active = activeProject.value;
    // A palette taken out of the document (a test's old mount) no longer reacts.
    if (!dialog.isConnected) return;
    if (open) {
      entries = buildEntries(model, active, deps);
      if (!wasOpen) {
        returnFocus = document.activeElement;
        input.value = "";
        dialog.showModal();
        input.focus();
      }
      refresh(!wasOpen);
    } else if (wasOpen) {
      dialog.close();
      const back = returnFocus;
      returnFocus = null;
      if (back instanceof HTMLElement && back !== document.body && back.isConnected) back.focus();
    }
    wasOpen = open;
  });

  input.addEventListener("input", () => refresh(true));

  input.addEventListener("keydown", (event) => {
    if (event.isComposing) return;
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      move(event.key === "ArrowDown" ? 1 : -1);
    } else if (event.key === "Enter") {
      event.preventDefault();
      choose(shown[highlight]);
    }
  });

  list.addEventListener("click", (event) => {
    const option = (event.target as HTMLElement).closest<HTMLElement>('[role="option"]');
    if (option) choose(shown[Number(option.dataset.index)]);
  });

  // Keep the focus in the input when an entry is pressed.
  list.addEventListener("mousedown", (event) => event.preventDefault());

  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) close();
  });
  dialog.addEventListener("cancel", (event) => {
    event.preventDefault();
    close();
  });
  // A late `close` from an earlier programmatic close must not shut a palette opened again since.
  dialog.addEventListener("close", () => {
    if (!dialog.open) close();
  });

  window.addEventListener(
    "keydown",
    (event) => {
      if (!shortcut.matches(event) || !dialog.isConnected) return;
      if (document.querySelector("dialog[open]:not(.palette)")) return;
      event.preventDefault();
      event.stopPropagation();
      paletteOpen.value = !paletteOpen.value;
    },
    { capture: true },
  );
}

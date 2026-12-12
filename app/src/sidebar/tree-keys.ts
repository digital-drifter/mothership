const ITEM = '[role="treeitem"]';

function allItems(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(ITEM));
}

/** Keeps exactly one tabbable item. Writes only when something is off. */
export function syncTabindex(root: HTMLElement, preferred?: HTMLElement | null): void {
  const items = allItems(root);
  const active =
    (preferred && items.includes(preferred) ? preferred : null) ??
    items.find((i) => i.getAttribute("tabindex") === "0") ??
    items[0];
  for (const item of items) {
    const want = item === active ? "0" : "-1";
    if (item.getAttribute("tabindex") !== want) item.setAttribute("tabindex", want);
  }
}

/** WAI-ARIA APG tree view keyboard support with a roving tabindex. Returns a detach function. */
export interface TreeKeyOptions {
  /** Shift+F10 or the context-menu key on a focused item (WKWebView doesn't send `contextmenu`). */
  onMenu: (item: HTMLElement) => void;
}

export function attachTreeKeys(root: HTMLElement, options: TreeKeyOptions): () => void {
  const focusItem = (item: HTMLElement | undefined): void => {
    if (!item) return;
    syncTabindex(root, item);
    item.focus();
  };

  const onFocusIn = (event: FocusEvent): void => {
    const item = (event.target as HTMLElement).closest<HTMLElement>(ITEM);
    if (item && item.getAttribute("tabindex") !== "0") syncTabindex(root, item);
  };

  const onKeyDown = (event: KeyboardEvent): void => {
    const item = (event.target as HTMLElement).closest<HTMLElement>(ITEM);
    if (!item || event.target !== item) return;
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const items = allItems(root);
    const index = items.indexOf(item);

    if (event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey)) {
      event.preventDefault();
      options.onMenu(item);
      return;
    }
    switch (event.key) {
      case "ArrowDown":
        focusItem(items[Math.min(index + 1, items.length - 1)]);
        break;
      case "ArrowUp":
        focusItem(items[Math.max(index - 1, 0)]);
        break;
      case "Home":
        focusItem(items[0]);
        break;
      case "End":
        focusItem(items[items.length - 1]);
        break;
      case "Enter":
      case " ":
        item.click();
        break;
      default:
        return;
    }
    event.preventDefault();
  };

  root.addEventListener("focusin", onFocusIn);
  root.addEventListener("keydown", onKeyDown);
  return () => {
    root.removeEventListener("focusin", onFocusIn);
    root.removeEventListener("keydown", onKeyDown);
  };
}

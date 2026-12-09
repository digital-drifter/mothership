const ITEM = '[role="treeitem"]';

function isHidden(item: HTMLElement): boolean {
  // A summary is visible when its own details' ancestors are open.
  let from: HTMLElement | null = item.tagName === "SUMMARY" ? item.parentElement?.parentElement ?? null : item.parentElement;
  while (from) {
    const details = from.closest("details");
    if (!details) return false;
    if (!details.open) return true;
    from = details.parentElement;
  }
  return false;
}

export function visibleItems(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(ITEM)).filter((i) => !isHidden(i));
}

function summaryOf(item: HTMLElement): HTMLElement | null {
  return item.closest("details")?.querySelector<HTMLElement>(":scope > summary") ?? null;
}

/** Keeps exactly one tabbable item. Writes only when something is off. */
export function syncTabindex(root: HTMLElement, preferred?: HTMLElement | null): void {
  const items = visibleItems(root);
  const all = Array.from(root.querySelectorAll<HTMLElement>(ITEM));
  const active =
    (preferred && items.includes(preferred) ? preferred : null) ??
    items.find((i) => i.getAttribute("tabindex") === "0") ??
    items[0];
  for (const item of all) {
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
    const items = visibleItems(root);
    const index = items.indexOf(item);
    const isSummary = item.tagName === "SUMMARY";
    const details = isSummary ? (item.parentElement as HTMLDetailsElement) : null;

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
      case "ArrowRight":
        if (details && !details.open) details.open = true;
        else if (details) focusItem(visibleItems(root)[index + 1]);
        break;
      case "ArrowLeft":
        if (details?.open) details.open = false;
        else if (!isSummary) focusItem(summaryOf(item) ?? undefined);
        break;
      case "Enter":
        if (isSummary) return; // the browser toggles a focused summary itself
        item.click();
        break;
      case " ":
        if (isSummary) return;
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

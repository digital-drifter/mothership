export interface Shell {
  rail: HTMLElement;
  sidebar: HTMLElement;
  header: HTMLElement;
  banner: HTMLElement;
  detail: HTMLElement;
  deck: HTMLElement;
  palette: HTMLElement;
}

function element<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  id: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  node.id = id;
  return node;
}

/** Builds the window layout inside `appRoot` and returns the containers later tasks mount into. */
export function buildShell(appRoot: HTMLElement): Shell {
  const rail = element("nav", "rail");
  rail.setAttribute("aria-label", "Projects");
  const railDrag = document.createElement("div");
  railDrag.className = "rail-drag";
  railDrag.setAttribute("data-tauri-drag-region", "");
  rail.append(railDrag);

  const sidebar = element("div", "content");

  const header = element("header", "header");
  header.setAttribute("data-tauri-drag-region", "");
  const banner = element("div", "banner");
  const detail = element("div", "detail");
  const deck = element("aside", "deck");
  const stage = element("div", "stage");
  stage.append(detail, deck);
  const main = element("main", "main");
  main.append(header, banner, stage);

  const palette = element("div", "palette-root");

  appRoot.replaceChildren(rail, sidebar, main, palette);
  return { rail, sidebar, header, banner, detail, deck, palette };
}

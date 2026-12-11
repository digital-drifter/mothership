# UI Redesign (Round 2) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebuild the main window's chrome as a project rail, a one-project sidebar, a header bar, a Processes slideout and a ⌘K palette, in the warm light/dark palettes, without changing what the app can do.

**Architecture:** Frontend only, plus window config. A new `activeProject` signal decides which project the sidebar shows; rail, header, slideout and palette are small modules that each mount into a container `main.ts` creates and react to the existing `sidebar` / `selected` signals. All colours become CSS custom properties defined with `light-dark()`.

**Tech Stack:** TypeScript, `@preact/signals-core`, xterm.js, sortablejs, Tauri 2, vitest + jsdom. New: `@fontsource-variable/geist`, `@fontsource/jetbrains-mono`.

**Spec:** `docs/superpowers/specs/2026-12-11-ui-redesign-design.md`. Read it before any task. The design frames it cites are saved for reference at
`https://claude.ai/artifact/JZn2a1h2zQF7gLM1fdxyvb` (frames "2a Combined" and "2b Combined Dark"); the spec's token table and the sizes quoted in this plan are enough to build from.

## Global Constraints

- Plain TypeScript with `@preact/signals-core`. No UI framework, no CSS framework.
- Every function has an explicit return type.
- vitest test names follow the file's existing style; new tests are written before the code.
- No change to the daemon, the protocol, `projects.json`, or the `SidebarModel` shape in `src/ipc.ts`.
- Nothing is fetched from the network at runtime. Fonts are imported from npm packages.
- Every new control is a real `<button>` / `<input>` with an accessible name and a visible `:focus-visible` ring. Icon-only buttons have `aria-label`. Decorative marks are `aria-hidden="true"`.
- Text contrast at least 4.5:1 in both themes.
- Animations are off under `prefers-reduced-motion: reduce`.
- The sidebar still writes nothing to the DOM when the model did not change (`reconcileRows` + `data-sig`).
- Window minimum size stays 700×400.
- All work is on branch `ui-redesign`. Run commands from `app/`. Tests: `npx vitest run <file>`; types: `npx tsc --noEmit`.
- `src/terminal/view.ts` and `src/terminal/view.test.ts` carry the user's own OSC 8 link work. Never revert it. Before Task 9, `git status` must show those two files clean (the user has committed them); if not, stop and ask.
- Each task stages only the files it lists (`git add <paths>`, never `git add -A`).

## Review Focus

1. **Stored active project is gone, or `localStorage` throws.** The first project becomes active; nothing throws. (Task 2)
2. **Project names shorter than two letters, with leading spaces, or starting with an emoji.** The tile shows what there is, split by code point, never half a character or an empty tile. (Task 2)
3. **A palette entry whose row disappeared while the palette was open** (session closed elsewhere). Running it does nothing or reports to the banner; it never throws, and the highlight stays inside the list. (Task 8)
4. **The palette shortcut pressed while another modal dialog is open** (New Note, a confirmation). The palette does not open on top of it. (Task 8)
5. **The active project switches while a row of another project is selected** (rail click, project removed). The selection moves to a row of the new project or to nothing; the header never names a row the sidebar is not showing. (Task 2)

---

## File Structure

| File | Responsibility |
|---|---|
| `src/platform.ts` (new) | Platform class on `<html>`, palette shortcut label and matcher |
| `src/tokens.css` (new) | Fonts, colour tokens, base element styles; imported by both windows |
| `src/styles.css` | Component styles, rewritten against the tokens |
| `src/state.ts` | Adds `activeProject`, `deckOpen`, `paletteOpen` |
| `src/project.ts` (new) | Row/project lookups, active-project rules, tile label, path shortening |
| `src/status.ts` (new) | `statusOf` and the status mark element, shared by sidebar, slideout, palette |
| `src/rail.ts` (new) | Project rail |
| `src/sidebar/render.ts` | Sidebar for the active project only |
| `src/header.ts` (new) | Header bar |
| `src/deck.ts` (new) | Processes slideout |
| `src/palette/entries.ts` (new) | Pure: build and filter palette entries |
| `src/palette/view.ts` (new) | Palette dialog and shortcut |
| `src/main.ts` | Builds the shell and mounts everything |
| `src-tauri/tauri.conf.json`, `tauri.dev.conf.json`, `capabilities/default.json` | Overlay title bar, drag permission |

---

### Task 1: Branch, fonts, tokens, platform

**Files:**
- Create: `src/platform.ts`, `src/platform.test.ts`, `src/tokens.css`
- Modify: `package.json` (deps), `src/styles.css`, `src/main.ts`, `src/settings.ts`

**Interfaces:**
- Produces:
  - `isMac(userAgent: string): boolean`
  - `applyPlatformClass(root: HTMLElement, userAgent: string): void` — adds `platform-mac` or `platform-other`
  - `paletteShortcut(mac: boolean): { label: string; matches: (event: KeyboardEvent) => boolean }`
  - CSS custom properties (names fixed here, values from the spec's token table):
    `--bg`, `--bg-rail`, `--bg-side`, `--border`, `--text`, `--muted`, `--tile`, `--tile-text`, `--row-selected`, `--row-selected-shadow`, `--hover`, `--green`, `--green-text`, `--warn`, `--focus`, `--font-ui`, `--font-mono`.

- [ ] **Step 1: Create the branch**

```bash
git checkout -b ui-redesign
```

- [ ] **Step 2: Write the failing tests** in `src/platform.test.ts`

```ts
test("isMac reads the user agent", () => {
  expect(isMac("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15")).toBe(true);
  expect(isMac("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Edg/120")).toBe(false);
});
test("applyPlatformClass sets one class", () => {
  const root = document.createElement("html");
  applyPlatformClass(root, "Macintosh");
  expect(root.className).toBe("platform-mac");
});
test("the mac shortcut is ⌘K and ignores Ctrl+K", () => {
  const s = paletteShortcut(true);
  expect(s.label).toBe("⌘K");
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", metaKey: true }))).toBe(true);
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", ctrlKey: true }))).toBe(false);
});
test("the other shortcut is Ctrl+Shift+K and leaves Ctrl+K to the shell", () => {
  const s = paletteShortcut(false);
  expect(s.label).toBe("Ctrl+Shift+K");
  expect(s.matches(new KeyboardEvent("keydown", { key: "K", ctrlKey: true, shiftKey: true }))).toBe(true);
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", ctrlKey: true }))).toBe(false);
});
```

- [ ] **Step 3: Run** `npx vitest run src/platform.test.ts` — FAIL (module missing).
- [ ] **Step 4: Implement `src/platform.ts`.** `matches` compares `event.key.toLowerCase() === "k"` and requires the other modifiers to be off (`altKey` always off).
- [ ] **Step 5: Run the test** — PASS.
- [ ] **Step 6: Install fonts**

```bash
npm install @fontsource-variable/geist @fontsource/jetbrains-mono
```

- [ ] **Step 7: Write `src/tokens.css`.** Import `@fontsource-variable/geist/index.css` and `@fontsource/jetbrains-mono/{400,500,700}.css`. Define the tokens on `:root` with `color-scheme: light dark` and `light-dark(<light>, <dark>)` using the spec's table. Values the table does not give:
  - `--row-selected-shadow: light-dark(0 1px 2px rgb(0 0 0 / 8%), none)`
  - `--warn: light-dark(oklch(0.5 0.12 70), oklch(0.82 0.14 85))`
  - `--focus: light-dark(#26231f, #ebe8e3)` (2px outline, 2px offset)
  - `--font-ui: "Geist Variable", -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif`
  - `--font-mono: "JetBrains Mono", ui-monospace, "SF Mono", Menlo, "Cascadia Mono", Consolas, monospace`

  Base rules: `html, body` margin 0, height 100%, `background: var(--bg)`, `color: var(--text)`, `font: 13px/1.4 var(--font-ui)`; `button` inherits font and colour; a shared `:focus-visible` outline.
- [ ] **Step 8: Wire it.** `src/main.ts` and `src/settings.ts` import `./tokens.css` before `./styles.css` and call `applyPlatformClass(document.documentElement, navigator.userAgent)`. Remove the `:root` and `html, body` rules from `styles.css`.
- [ ] **Step 9: Verify** `npx vitest run && npx tsc --noEmit && npx vite build` — all pass; the build output contains `.woff2` files.
- [ ] **Step 10: Commit**

```bash
git add package.json package-lock.json src/platform.ts src/platform.test.ts src/tokens.css src/styles.css src/main.ts src/settings.ts
git commit -m "Add design tokens, bundled fonts and platform helpers"
```

---

### Task 2: Active project

**Files:**
- Create: `src/project.ts`, `src/project.test.ts`
- Modify: `src/state.ts`, `src/selection.ts` (use `rowsOf` / `allRows` from `project.ts`), `src/menu.ts`, `src/menu.test.ts`

**Interfaces:**
- Produces, in `src/state.ts`:
  - `export const OTHER = ":other"` — the active-project value for "Other sessions". (The spec says `"other"`; a project slug could be exactly that, so the sentinel has a colon.)
  - `activeProject: Signal<string | null>`, `deckOpen: Signal<boolean>`, `paletteOpen: Signal<boolean>` (both false initially)
- Produces, in `src/project.ts`:
  - `rowsOf(project: ProjectSection): Row[]`
  - `allRows(model: SidebarModel): Row[]`
  - `ownerOf(model: SidebarModel, rowId: string): string | null` — project slug, `OTHER`, or null
  - `sectionOf(model: SidebarModel | null, slug: string | null): ProjectSection | null`
  - `resolveActive(model: SidebarModel, wanted: string | null): string | null`
  - `setActiveProject(slug: string): void`
  - `followActiveProject(): () => void` — starts the effects, returns a stop function
  - `tileLabel(name: string): string`
  - `shortenHome(path: string, home: string | null): string`
  - `runningCommandCount(section: ProjectSection): number`

- [ ] **Step 1: Write the failing tests** in `src/project.test.ts`. Build models with a small `row(id, over)` / `project(slug, over)` helper as in `sidebar/render.test.ts`. Reset `sidebar`, `selected`, `activeProject` and `localStorage` in `beforeEach`.

```ts
test("resolveActive keeps a wanted project that exists", () => {
  expect(resolveActive(model([project("a"), project("b")]), "b")).toBe("b");
});
test("resolveActive falls back to the first project when the wanted one is gone", () => {
  expect(resolveActive(model([project("a")]), "zzz")).toBe("a");
});
test("resolveActive keeps OTHER only while there are other sessions", () => {
  expect(resolveActive(model([project("a")], [row("x")]), OTHER)).toBe(OTHER);
  expect(resolveActive(model([project("a")]), OTHER)).toBe("a");
});
test("resolveActive is null with no projects and no other sessions", () => {
  expect(resolveActive(model([]), "a")).toBeNull();
});
test("ownerOf finds the project of a row, OTHER, or null", () => {
  const m = model([project("a", { notes: [row("n1", { kind: "note" })] })], [row("x")]);
  expect(ownerOf(m, "n1")).toBe("a");
  expect(ownerOf(m, "x")).toBe(OTHER);
  expect(ownerOf(m, "nope")).toBeNull();
});
test("tileLabel is the first two letters, lower case", () => {
  expect(tileLabel("EventSprout")).toBe("ev");
  expect(tileLabel("  Mothership")).toBe("mo");
  expect(tileLabel("x")).toBe("x");
  expect(tileLabel("🛸 ship")).toBe("🛸s"); // code points, spaces skipped
  expect(tileLabel("   ")).toBe("?");
});
test("shortenHome replaces the home folder with ~", () => {
  expect(shortenHome("/Users/b/code/es", "/Users/b")).toBe("~/code/es");
  expect(shortenHome("/Users/bob/code", "/Users/b")).toBe("/Users/bob/code");
  expect(shortenHome("C:\\Users\\b\\es", "C:\\Users\\b")).toBe("~\\es");
  expect(shortenHome("/x", null)).toBe("/x");
});
test("runningCommandCount counts running commands only", () => {
  const p = project("a", { agents: [row("g")], commands: [row("c1", { kind: "command" }), row("c2", { kind: "command", state: { state: "notStarted" } })] });
  expect(runningCommandCount(p)).toBe(1);
});
test("at start the stored project is used, else the first", () => {
  localStorage.setItem("activeProject", "b");
  sidebar.value = model([project("a"), project("b")]);
  const stop = followActiveProject();
  expect(activeProject.value).toBe("b");
  stop();
});
test("a stored project that no longer exists falls back to the first", () => {
  localStorage.setItem("activeProject", "gone");
  sidebar.value = model([project("a")]);
  const stop = followActiveProject();
  expect(activeProject.value).toBe("a");
  stop();
});
test("a throwing localStorage does not break startup", () => {
  const spy = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("denied"); });
  sidebar.value = model([project("a")]);
  const stop = followActiveProject();
  expect(activeProject.value).toBe("a");
  stop(); spy.mockRestore();
});
test("setActiveProject selects the row last selected there, else the first row, else nothing", () => {
  sidebar.value = model([project("a", { agents: [row("a1"), row("a2")] }), project("b", { agents: [row("b1")] }), project("c")]);
  const stop = followActiveProject();
  selected.value = "a2";
  setActiveProject("b");
  expect(selected.value).toBe("b1");
  setActiveProject("a");
  expect(selected.value).toBe("a2");
  setActiveProject("c");
  expect(selected.value).toBeNull();
  stop();
});
test("selecting a row in another project makes that project active", () => {
  sidebar.value = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
  const stop = followActiveProject();
  selected.value = "b1";
  expect(activeProject.value).toBe("b");
  stop();
});
test("removing the active project activates the first and drops its selection", () => {
  sidebar.value = model([project("a", { agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
  const stop = followActiveProject();
  setActiveProject("b");
  sidebar.value = model([project("a", { agents: [row("a1")] })]);
  expect(activeProject.value).toBe("a");
  expect(selected.value).toBe("a1");
  stop();
});
```

  In `src/menu.test.ts`, change the `project_N` tests to assert `activeProject.value` equals the Nth project's slug and `selected.value` its first row (they currently assert through `revealProject`).

- [ ] **Step 2: Run** `npx vitest run src/project.test.ts src/menu.test.ts` — FAIL.
- [ ] **Step 3: Implement.**
  - `tileLabel`: `Array.from(name).filter((c) => c.trim() !== "").slice(0, 2).join("").toLowerCase()`, or `"?"` if empty.
  - `shortenHome`: only when `path === home` or `path` starts with `home` followed by `/` or `\`.
  - `setActiveProject`: sets the signal, stores it (`try`/`catch`), then sets `selected` to the remembered row if it still exists in that project, else the project's first row (for `OTHER`: first other session), else null.
  - `followActiveProject`: one effect resolves `activeProject` against each new model (reading `localStorage` the first time), and when the resolved value changed because the old project vanished, applies the same selection rule as `setActiveProject`. A second effect watches `selected`: records it as the last row of its owner (a module-level `Map<string, string>`), and if its owner differs from `activeProject`, sets and stores `activeProject` (without touching `selected`).
  - `menu.ts` `showProject(n)`: `setActiveProject(project.slug)`; drop the `revealProject` import.
  - `selection.ts`: import `rowsOf` / `allRows` from `./project` and delete its local copy.
- [ ] **Step 4: Run the tests** — PASS. Run `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 5: Commit**

```bash
git add src/project.ts src/project.test.ts src/state.ts src/selection.ts src/menu.ts src/menu.test.ts
git commit -m "Track the active project and restore each project's selection"
```

---

### Task 3: Layout shell and title bar

**Files:**
- Modify: `src/main.ts`, `src/styles.css`, `src-tauri/tauri.conf.json`, `src-tauri/tauri.dev.conf.json`, `src-tauri/capabilities/default.json`
- Create: `src/shell.ts`, `src/shell.test.ts`

**Interfaces:**
- Consumes: `followActiveProject()` (Task 2).
- Produces: `buildShell(appRoot: HTMLElement): Shell` where

```ts
export interface Shell {
  rail: HTMLElement;     // <nav id="rail" aria-label="Projects">
  sidebar: HTMLElement;  // <div id="content">  (id kept: existing CSS and tests use it)
  header: HTMLElement;   // <header id="header">
  banner: HTMLElement;   // <div id="banner">
  detail: HTMLElement;   // <div id="detail">
  deck: HTMLElement;     // <aside id="deck"> inside #detail's parent, over the detail area
  palette: HTMLElement;  // <div id="palette-root"> at the end of appRoot
}
```

  DOM: `appRoot > rail, sidebar, main#main`; `main > header, banner, div#stage`; `#stage > detail, deck` (`#stage` is `position: relative; flex: 1; min-height: 0`).

- [ ] **Step 1: Write the failing test** in `src/shell.test.ts`

```ts
test("buildShell lays out rail, sidebar and main with the detail stage", () => {
  const root = document.createElement("div");
  const shell = buildShell(root);
  expect(Array.from(root.children).map((c) => c.id)).toEqual(["rail", "content", "main", "palette-root"]);
  expect(shell.header.parentElement?.id).toBe("main");
  expect(shell.banner.previousElementSibling).toBe(shell.header);
  expect(shell.deck.parentElement).toBe(shell.detail.parentElement);
  expect(shell.rail.getAttribute("aria-label")).toBe("Projects");
});
test("the rail's top strip and the header are window drag regions", () => {
  const shell = buildShell(document.createElement("div"));
  expect(shell.rail.querySelector(".rail-drag")?.hasAttribute("data-tauri-drag-region")).toBe(true);
  expect(shell.header.hasAttribute("data-tauri-drag-region")).toBe(true);
});
```

- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement `buildShell`,** and use it in `main.ts` `start()`: mount banner, sidebar, terminal and notes into the shell's containers exactly as today; call `followActiveProject()` before the first `sidebar.value` assignment. The non-Tauri fallback at the bottom of `main.ts` uses `buildShell` too and mounts the sidebar into `shell.sidebar`.
- [ ] **Step 4: Styles.** `#app`: `display: grid; grid-template-columns: 60px 224px minmax(0, 1fr); height: 100%`. `#rail`: `background: var(--bg-rail)`; `.rail-drag` is 38px tall under `.platform-mac`, 14px otherwise. `#content`: `background: var(--bg-side); border-right: 1px solid var(--border); padding: 14px 8px`. `#main`: flex column, `min-width: 0`. `#header`: `height: 44px; flex: none; border-bottom: 1px solid var(--border)`. `#deck`: absolute, `top: 0; right: 0; bottom: 0; width: min(348px, 100%)`. Delete the old two-column `#app` and `#banner { grid-column }` rules.
- [ ] **Step 5: Window config.** In the `main` window object of **both** `tauri.conf.json` and `tauri.dev.conf.json` add `"titleBarStyle": "Overlay"`, `"hiddenTitle": true`, `"trafficLightPosition": { "x": 12, "y": 18 }`. (Both files, because the dev config replaces the whole `windows` array. These keys only take effect on macOS; this replaces the spec's separate macOS config file. Confirm the key names against `src-tauri/gen/schemas/` before relying on them.) Add `"core:window:allow-start-dragging"` to `capabilities/default.json`.
- [ ] **Step 6: Verify** `npx vitest run && npx tsc --noEmit` — PASS. Then `npm run app:dev` on macOS and check by eye: the window buttons sit inside the rail; the window drags by the rail top and the header; clicking a sidebar row still shows its terminal. If the window buttons overlap the sidebar, raise the rail's grid column (up to 72px) and adjust `trafficLightPosition` until they sit inside it.
- [ ] **Step 7: Commit**

```bash
git add src/shell.ts src/shell.test.ts src/main.ts src/styles.css src-tauri/tauri.conf.json src-tauri/tauri.dev.conf.json src-tauri/capabilities/default.json
git commit -m "Lay out the window as rail, sidebar and main with an overlay title bar"
```

---

### Task 4: Project rail

**Files:**
- Create: `src/rail.ts`, `src/rail.test.ts`
- Modify: `src/main.ts`, `src/styles.css`

**Interfaces:**
- Consumes: `activeProject`, `OTHER`, `setActiveProject`, `tileLabel`, `sectionOf`; `runningSessionCount`, `addProject`, `runProjectAction` from `sidebar/actions`; `projectMenu`, `popup` from `sidebar/menus`.
- Produces: `mountRail(root: HTMLElement): void` — appends into `root` after its `.rail-drag` strip.

- [ ] **Step 1: Write the failing tests** in `src/rail.test.ts` (mock `./sidebar/menus` `popup` and `./sidebar/actions` `addProject` / `runProjectAction` the way `sidebar/render.test.ts` mocks `popup`).

```ts
test("one tile per project with a two-letter label and its full name", () => {
  mount([project("es", { name: "EventSprout" }), project("mo", { name: "mothership" })]);
  const tiles = root.querySelectorAll<HTMLButtonElement>("button.rail-tile[data-id]");
  expect(Array.from(tiles).map((t) => t.querySelector(".rail-label")?.textContent)).toEqual(["ev", "mo"]);
  expect(tiles[0]?.getAttribute("aria-label")).toBe("EventSprout");
  expect(tiles[0]?.title).toBe("EventSprout");
});
test("the active tile is marked and a click changes it", () => {
  mount([project("a"), project("b")]);
  activeProject.value = "a";
  expect(tile("a").getAttribute("aria-current")).toBe("true");
  tile("b").click();
  expect(activeProject.value).toBe("b");
  expect(tile("a").hasAttribute("aria-current")).toBe(false);
});
test("a tile shows the running dot only while something runs", () => {
  mount([project("a", { agents: [row("g")] }), project("b", { agents: [row("h", { state: { state: "exited", code: 0 } })] })]);
  expect(tile("a").querySelector(".rail-dot")).not.toBeNull();
  expect(tile("b").querySelector(".rail-dot")).toBeNull();
  expect(tile("a").getAttribute("aria-label")).toBe("a, running");
});
test("a missing folder shows a warning mark instead of the dot", () => {
  mount([project("a", { folderMissing: true, agents: [row("g")] })]);
  expect(tile("a").querySelector(".rail-warning")).not.toBeNull();
  expect(tile("a").querySelector(".rail-dot")).toBeNull();
  expect(tile("a").getAttribute("aria-label")).toBe("a, folder missing");
});
test("the + tile adds a project", () => {
  mount([]);
  root.querySelector<HTMLButtonElement>(".rail-add")?.click();
  expect(mocks.addProject).toHaveBeenCalled();
});
test("the other-sessions tile appears only when there are any", () => {
  mount([project("a")]);
  expect(root.querySelector(".rail-other")).toBeNull();
  sidebar.value = model([project("a")], [row("x")]);
  root.querySelector<HTMLButtonElement>(".rail-other")?.click();
  expect(activeProject.value).toBe(OTHER);
});
test("right-click on a tile opens the project menu", () => {
  mount([project("a")]);
  tile("a").dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true, clientX: 5, clientY: 5 }));
  expect(mocks.popup.mock.calls[0]?.[0]).toEqual(projectMenu());
});
test("Shift+F10 on a tile opens the project menu", () => { /* keydown F10 + shiftKey → popup called once */ });
test("arrow keys move focus between tiles", () => {
  mount([project("a"), project("b")]);
  tile("a").focus();
  tile("a").dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }));
  expect(document.activeElement).toBe(tile("b"));
});
test("an unchanged model writes nothing to the rail", () => { /* MutationObserver over root; re-assign an equal model; expect zero records */ });
```

- [ ] **Step 2: Run** `npx vitest run src/rail.test.ts` — FAIL.
- [ ] **Step 3: Implement `mountRail`.** Tiles are `<button type="button" class="rail-tile" data-id=slug>` in a `<div class="rail-tiles">`, reconciled with `reconcileRows` (import from `sidebar/render`) using `{ id: slug, name, running, folderMissing }` as the signature. Order: project tiles, `.rail-add` (label "+", `aria-label="Add project"`), then `.rail-other` (label "⋯", `aria-label="Other sessions"`) pushed to the bottom with `margin-top: auto`. Guard the keyboard-menu echo the same way `sidebar/render.ts` does with `lastKeyboardMenu`.
- [ ] **Step 4: Styles** from the frame: tile 38×38, radius 10, `background: var(--tile)`, `color: var(--tile-text)`, 13px/600; active tile `background: var(--text); color: var(--bg)`; `.rail-dot` 9px circle, `background: var(--green)`, `border: 2px solid var(--bg-rail)`, at top/right −3px; `.rail-warning` same place, `background: var(--warn)`; `.rail-add` 1.5px dashed border, 18px "+"; 10px gap, centred.
- [ ] **Step 5: Mount it** in `main.ts`: `mountRail(shell.rail)`.
- [ ] **Step 6: Run** `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 7: Commit**

```bash
git add src/rail.ts src/rail.test.ts src/main.ts src/styles.css
git commit -m "Add the project rail"
```

---

### Task 5: Sidebar for one project

**Files:**
- Create: `src/status.ts`, `src/status.test.ts`
- Modify: `src/sidebar/render.ts`, `src/sidebar/render.test.ts`, `src/sidebar/tree-keys.ts`, `src/sidebar/tree-keys.test.ts`, `src/styles.css`

**Interfaces:**
- Consumes: `activeProject`, `OTHER`, `sectionOf`, `shortenHome`, `allRows`.
- Produces:
  - `src/status.ts`: `statusOf(row: Row): { cls: string; label: string }` (moved unchanged from `render.ts`) and `statusMark(row: Row): HTMLElement` — a `<span class="status …" role="img" aria-label=label title=label>`.
  - `mountSidebar(root: HTMLElement): void` — same name, new content. `revealProject` is deleted.

- [ ] **Step 1: Write the failing tests.** `src/status.test.ts`: `statusOf` for busy / running / exited with code / exited without / not started returns the classes and labels it returns today; `statusMark` carries `role="img"` and the label. In `src/sidebar/render.test.ts`, replace the tests that walk `details.project` with:

```ts
test("the sidebar shows only the active project", () => {
  mount([project("a", { name: "Alpha", agents: [row("a1")] }), project("b", { agents: [row("b1")] })]);
  activeProject.value = "a";
  expect(root.querySelector(".side-name")?.textContent).toBe("Alpha");
  expect(ids(".row-item")).toEqual(["a1"]);
  activeProject.value = "b";
  expect(ids(".row-item")).toEqual(["b1"]);
});
test("the header shows the folder with the home folder shortened", async () => {
  mocks.homeDir.mockResolvedValue("/Users/b");
  mount([project("a", { path: "/Users/b/code/a" })]);
  await flush();
  expect(root.querySelector(".side-path")?.textContent).toBe("~/code/a");
});
test("a missing folder replaces the path with a warning", () => {
  mount([project("a", { folderMissing: true })]);
  expect(root.querySelector(".side-path")?.textContent).toBe("Folder missing");
  expect(root.querySelector(".side-path")?.classList.contains("side-warning")).toBe(true);
});
test("all four groups show their title and + even when empty", () => {
  mount([project("a")]);
  expect(Array.from(root.querySelectorAll(".group-title")).map((t) => t.textContent)).toEqual(["Agents", "Commands", "Terminals", "Notes"]);
  expect(root.querySelectorAll(".group-add")).toHaveLength(4);
});
test("OTHER shows the other sessions with no + buttons", () => {
  mount([project("a")], [row("x")]);
  activeProject.value = OTHER;
  expect(root.querySelector(".side-name")?.textContent).toBe("Other sessions");
  expect(ids(".row-item")).toEqual(["x"]);
  expect(root.querySelectorAll(".group-add")).toHaveLength(0);
});
test("with no projects the sidebar offers Add Project", () => {
  mount([]);
  expect(root.querySelector(".sidebar-empty")?.textContent).toContain("No projects yet");
  root.querySelector<HTMLButtonElement>(".add-project")?.click();
  expect(mocks.addProject).toHaveBeenCalled();
});
test("switching away and back keeps a group's drag order override", () => { /* set override via the existing drag hooks, switch a→b→a, order still overridden */ });
```

  Keep, adapted to the single-project DOM (queries drop the `details.project` prefix): the `reconcileRows` tests, row status / detail / action-button tests, unsaved-note mark, folder-missing disabling of `+` and start, context-menu tests for rows, selection clearing when a row vanishes, and the "unchanged model writes nothing" test. Delete only the folding and `revealProject` tests. In `tree-keys.test.ts`, replace the `<details>`/`<summary>` cases with: Left and Right on a row do nothing and do not throw; Up/Down/Home/End/Enter/Space/Shift+F10 as before.

- [ ] **Step 2: Run** `npx vitest run src/status.test.ts src/sidebar` — FAIL.
- [ ] **Step 3: Implement.** One project section element per slug is still created lazily and kept in a `Map` (so its Sortables and overrides survive switching); only the active one is attached under the tree. A section is `<div class="project" data-id>` (no `<details>`). Above the tree: `<div class="side-head" data-tauri-drag-region>` with `.side-name` and `.side-path`. `homeDir()` from `@tauri-apps/api/path` is fetched once at mount; on failure the full path is shown. Sections of removed projects are destroyed as today. Remove `foldedSlugs`, `setFolded`, `revealProject`, and the footer. In `tree-keys.ts`, remove the `<details>` logic (`isHidden`, `summaryOf`, the ArrowLeft/ArrowRight branches); every `[role="treeitem"]` under the root is visible.
- [ ] **Step 4: Styles** from the frame: `.side-name` 15px/600; `.side-path` 11px mono, `color: var(--muted)`, one line with ellipsis; `.group-title` 11.5px/500 muted, not upper-cased; `.row` height 30px, radius 7px, gap 9px, padding 0 8px; `.row[aria-selected="true"]` `background: var(--row-selected); box-shadow: var(--row-selected-shadow)`; `.row:hover` (not selected) `background: var(--hover)`; `.status` 7px — `.not-started` 1.5px ring in `var(--muted)`, `.running` `var(--green)`, `.exited` filled `var(--muted)`; `.row-detail` 11px muted; `.row-action` 22×22, radius 6, muted, hover `var(--hover)`.
- [ ] **Step 5: Run** `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 6: Commit**

```bash
git add src/status.ts src/status.test.ts src/sidebar src/styles.css
git commit -m "Show one project at a time in the sidebar"
```

---

### Task 6: Header bar

**Files:**
- Create: `src/header.ts`, `src/header.test.ts`
- Modify: `src/main.ts`, `src/styles.css`

**Interfaces:**
- Consumes: `activeProject`, `OTHER`, `deckOpen`, `paletteOpen`, `sectionOf`, `ownerOf`, `allRows`, `runningCommandCount`, `paletteShortcut`, `isMac`.
- Produces:
  - `headerText(model: SidebarModel | null, selectedId: string | null, active: string | null): { name: string; context: string }`
  - `mountHeader(root: HTMLElement): void`

- [ ] **Step 1: Write the failing tests**

```ts
test("headerText names the selected row, its kind and its project", () => {
  const m = model([project("es", { name: "EventSprout", commands: [row("c", { kind: "command", name: "Dev Server" })] })]);
  expect(headerText(m, "c", "es")).toEqual({ name: "Dev Server", context: "command · EventSprout" });
});
test("headerText for a row outside every project", () => {
  expect(headerText(model([], [row("x", { kind: "terminal", name: "T" })]), "x", OTHER)).toEqual({ name: "T", context: "terminal · other" });
});
test("headerText with nothing selected is the project name alone", () => {
  expect(headerText(model([project("es", { name: "EventSprout" })]), null, "es")).toEqual({ name: "EventSprout", context: "" });
  expect(headerText(null, null, null)).toEqual({ name: "", context: "" });
});
test("the Actions button shows the shortcut and opens the palette", () => {
  mount();
  const b = root.querySelector<HTMLButtonElement>(".header-actions")!;
  expect(b.textContent).toContain(paletteShortcut(isMac(navigator.userAgent)).label);
  b.click();
  expect(paletteOpen.value).toBe(true);
});
test("the Processes button counts running commands and toggles the slideout", () => {
  mount(model([project("a", { commands: [row("c1", { kind: "command" }), row("c2", { kind: "command" }), row("c3", { kind: "command", state: { state: "notStarted" } })] })]));
  const b = root.querySelector<HTMLButtonElement>(".header-processes")!;
  expect(b.querySelector(".header-count")?.textContent).toBe("2");
  expect(b.querySelector(".status.running")).not.toBeNull();
  expect(b.getAttribute("aria-pressed")).toBe("false");
  b.click();
  expect(deckOpen.value).toBe(true);
  expect(b.getAttribute("aria-pressed")).toBe("true");
});
test("with nothing running the Processes button has no dot and no number", () => { /* .header-count empty, no .status */ });
test("the Processes button is hidden for other sessions and with no project", () => {
  mount(model([], [row("x")])); activeProject.value = OTHER;
  expect(root.querySelector<HTMLButtonElement>(".header-processes")!.hidden).toBe(true);
});
```

- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.** `root` content: `<span class="header-name">`, `<span class="header-context">`, then `<div class="header-buttons">` with the two buttons. The name and context spans also carry `data-tauri-drag-region` so the bar drags from its text.
- [ ] **Step 4: Styles** from the frame: padding `0 14px 0 20px`, gap 10px; `.header-name` 600; `.header-context` 12px muted; buttons 28px high, radius 7, `border: 1px solid var(--border)`, 12px, padding 0 10px, hover `var(--hover)`; pressed Processes `background: var(--hover)`; the shortcut in 11px mono.
- [ ] **Step 5: Mount** in `main.ts`; run `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 6: Commit**

```bash
git add src/header.ts src/header.test.ts src/main.ts src/styles.css
git commit -m "Add the header bar"
```

---

### Task 7: Processes slideout

**Files:**
- Create: `src/deck.ts`, `src/deck.test.ts`
- Modify: `src/main.ts`, `src/styles.css`

**Interfaces:**
- Consumes: `deckOpen`, `activeProject`, `sectionOf`, `selected`, `statusMark`, `startCommand(section, row)`, `stopSession(row)` from `sidebar/actions`.
- Produces:
  - `deckLists(section: ProjectSection): { running: Row[]; idle: Row[] }` — commands only, model order
  - `mountDeck(root: HTMLElement): void` — also restores `deckOpen` from `localStorage` key `deckOpen` and stores changes

- [ ] **Step 1: Write the failing tests**

```ts
test("deckLists splits commands into running and not running", () => {
  const p = project("a", { agents: [row("g")], commands: [cmd("c1"), cmd("c2", { state: { state: "notStarted" } }), cmd("c3", { state: { state: "exited", code: 1 } })] });
  expect(deckLists(p).running.map((r) => r.id)).toEqual(["c1"]);
  expect(deckLists(p).idle.map((r) => r.id)).toEqual(["c2", "c3"]);
});
test("the slideout is inert and off-screen while closed, and closed by default", () => {
  mount(); expect(deckOpen.value).toBe(false); expect(root.inert).toBe(true); expect(root.classList.contains("open")).toBe(false);
});
test("the stored open state is restored", () => { localStorage.setItem("deckOpen", "true"); mount(); expect(deckOpen.value).toBe(true); });
test("a running card stops its command and selects it by name", () => {
  open(model([project("a", { commands: [cmd("c1", { name: "Admin" })] })]));
  root.querySelector<HTMLButtonElement>('.deck-card [aria-label="Stop Admin"]')!.click();
  expect(mocks.stopSession).toHaveBeenCalledWith(expect.objectContaining({ id: "c1" }));
  root.querySelector<HTMLButtonElement>(".deck-card-name")!.click();
  expect(selected.value).toBe("c1");
});
test("Run starts a command that is not running", () => { /* .deck-run click → startCommand(section, row) */ });
test("Run is disabled when the folder is missing", () => { /* button.disabled */ });
test("an exited command shows its exit detail", () => { /* .deck-detail text "Exited (code 1)" */ });
test("Stop all stops every running command and is hidden when none run", () => { /* two running → two stopSession calls; none → .deck-stop-all hidden */ });
test("a project without commands says so", () => { expect(root.querySelector(".deck-empty")?.textContent).toBe("No commands in this project."); });
test("Close and Escape close it", () => {
  open(); root.querySelector<HTMLButtonElement>(".deck-close")!.click(); expect(deckOpen.value).toBe(false);
  deckOpen.value = true;
  root.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true })); expect(deckOpen.value).toBe(false);
});
test("it closes itself when there is no project to show", () => { open(); activeProject.value = OTHER; expect(root.inert).toBe(true); });
```

- [ ] **Step 2: Run** — FAIL.
- [ ] **Step 3: Implement.** Structure: a top line (`Running` label, `.deck-stop-all`, `.deck-close`), a `.deck-running` list of `.deck-card`s, a `Not running` label, a `.deck-idle` list. A card is one `<div>` with the status mark, a `<button class="deck-card-name">` and the stop button; leave it a column container so a log section can be appended later. Both lists use `reconcileRows`. `root.inert` and class `open` follow `deckOpen && section !== null`; when `OTHER`/null is active the stored preference is left alone.
- [ ] **Step 4: Styles** from the frame: `background: var(--bg-side)`, left border, `box-shadow: -16px 0 40px rgb(0 0 0 / 8%)`, padding 14px, gap 10px, `transform: translateX(105%)` → `.open { transform: none }`, `transition: transform 0.22s ease` (none under reduced motion); card radius 10, `border: 1px solid var(--border)`, `background: var(--bg)`, padding 10px 12px; idle rows 32px, radius 7, hover `var(--hover)`; `.deck-run` 11.5px/500 `color: var(--green-text)`; lists scroll (`overflow: auto; min-height: 0`).
- [ ] **Step 5: Mount** in `main.ts`; run `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 6: Commit**

```bash
git add src/deck.ts src/deck.test.ts src/main.ts src/styles.css
git commit -m "Add the Processes slideout"
```

---

### Task 8: Action palette

**Files:**
- Create: `src/palette/entries.ts`, `src/palette/entries.test.ts`, `src/palette/view.ts`, `src/palette/view.test.ts`
- Modify: `src/sidebar/render.ts` (export the agent "+" menu opener), `src/main.ts`, `src/styles.css`

**Interfaces:**
- Consumes: `paletteOpen`, `activeProject`, `selected`, `sidebar`, `banner`, `paletteShortcut`, `isMac`, `statusMark`, `sectionOf`, `ownerOf`; from `sidebar/actions`: `startCommand`, `stopSession`, `restartSession`, `newTerminal`, `newCommand`, `newNote`, `addProject`; `api.openSettings`.
- Produces:

```ts
export interface PaletteEntry {
  id: string;                    // stable, unique: "run:<rowId>", "stop:<rowId>", "restart:<rowId>", "stop-all", "new-terminal", "new-command", "new-note", "new-agent", "add-project", "settings", "go:<rowId>"
  section: "Actions" | "Go to";
  verb: string;                  // "Run", "Stop", "Restart", "New", "" for Go to
  label: string;                 // command or row name, or the rest of the action's text
  hint: string;                  // Go to: project name ("other" for other sessions); else ""
  row: Row | null;               // Go to: for the status mark
  run: () => void | Promise<void>;
}
export interface PaletteDeps { openAgentMenu: (section: ProjectSection) => Promise<void>; }
export function buildEntries(model: SidebarModel | null, active: string | null, deps: PaletteDeps): PaletteEntry[];
export function filterEntries(entries: PaletteEntry[], query: string): PaletteEntry[];
export function mountPalette(root: HTMLElement, deps: PaletteDeps): void;
```

  `sidebar/render.ts` exports `openAgentMenu(section: ProjectSection, at?: { x: number; y: number }): Promise<void>` — the body of today's agent branch of `openAddMenu`, which then calls it.

- [ ] **Step 1: Write the failing tests for `entries.ts`**

```ts
test("commands get Run when not running, Stop and Restart when running", () => {
  const e = build(model([project("a", { commands: [cmd("c1", { name: "Admin" }), cmd("c2", { name: "Box", state: { state: "notStarted" } })] })]), "a");
  expect(texts(e, "Actions").slice(0, 4)).toEqual(["Stop Admin", "Restart Admin", "Run Box", "Stop all commands"]);
});
test("the fixed actions follow in order", () => {
  expect(texts(build(model([project("a")]), "a"), "Actions")).toEqual(["New terminal", "New command…", "New note…", "New agent…", "Add project…", "Settings…"]);
});
test("a missing folder leaves out Run, Restart and the New entries except note", () => {
  const e = build(model([project("a", { folderMissing: true, commands: [cmd("c1"), cmd("c2", { state: { state: "notStarted" } })] })]), "a");
  expect(texts(e, "Actions")).toEqual(["Stop c1", "Stop all commands", "New note…", "Add project…", "Settings…"]);
});
test("with OTHER or no project only Add project and Settings are offered", () => {
  expect(texts(build(model([], [row("x")]), OTHER), "Actions")).toEqual(["Add project…", "Settings…"]);
});
test("Go to lists every row of every project and the other sessions", () => {
  const e = build(model([project("a", { name: "Alpha", agents: [row("a1")], notes: [row("n", { kind: "note" })] }), project("b", { name: "Beta", terminals: [row("b1")] })], [row("x")]), "a");
  expect(e.filter((x) => x.section === "Go to").map((x) => [x.label, x.hint])).toEqual([["a1", "Alpha"], ["n", "Alpha"], ["b1", "Beta"], ["x", "other"]]);
});
test("a Go to entry selects its row", () => { /* run() → selected.value === id */ });
test("ids are unique even when names repeat", () => { /* two commands named "dev" → distinct ids */ });
test("filterEntries matches verb and label, ignoring case, as plain text", () => {
  const e = build(model([project("a", { commands: [cmd("c1", { name: "Dev (admin)" })] })]), "a");
  expect(filterEntries(e, "stop dev").map((x) => x.id)).toEqual(["stop:c1"]);
  expect(filterEntries(e, "(ADMIN)").map((x) => x.id)).toEqual(["stop:c1", "restart:c1", "go:c1"]);
  expect(filterEntries(e, ".*")).toEqual([]);
  expect(filterEntries(e, "   ")).toEqual(e);
});
```

  The match text of an entry is `` `${verb} ${label} ${hint}`.trim().toLowerCase() ``; the query is trimmed and lower-cased and tested with `includes`.

- [ ] **Step 2: Run** `npx vitest run src/palette/entries.test.ts` — FAIL. **Step 3: Implement `entries.ts`.** Each `run` looks its row and section up again in `sidebar.peek()` when called and returns without doing anything if either is gone. **Step 4: Run** — PASS.

- [ ] **Step 5: Write the failing tests for `view.ts`**

```ts
test("the shortcut opens and closes the palette, and stops the event", () => {
  mount();
  const e = press({ key: "k", metaKey: mac, ctrlKey: !mac, shiftKey: !mac });
  expect(paletteOpen.value).toBe(true);
  expect(e.defaultPrevented).toBe(true);
  expect(dialog().hasAttribute("open")).toBe(true);
  press({ key: "k", metaKey: mac, ctrlKey: !mac, shiftKey: !mac });
  expect(paletteOpen.value).toBe(false);
});
test("the shortcut does nothing while another dialog is open", () => {
  mount();
  const other = document.createElement("dialog"); other.className = "app-dialog"; document.body.append(other); other.showModal();
  press(shortcutKeys);
  expect(paletteOpen.value).toBe(false);
  other.remove();
});
test("opening focuses an empty input and highlights the first entry", () => { /* input.value === "", first option aria-selected="true", input aria-activedescendant === its id */ });
test("typing filters and re-highlights the first match", () => { /* input "settings" → one option, selected */ });
test("ArrowDown and ArrowUp move the highlight and wrap", () => { /* Up from first → last */ });
test("Enter runs the highlighted entry and closes", async () => { /* filter "settings", Enter → api.openSettings called, paletteOpen false */ });
test("clicking an entry runs it and closes", () => {});
test("Escape and a backdrop click close without running anything", () => {});
test("no match shows No matches and Enter does nothing", () => { /* .palette-empty text; Enter keeps it open, nothing throws */ });
test("closing returns focus to where it was", () => { /* focus a button, open, close → document.activeElement is that button */ });
test("a failing action reports to the banner", async () => { /* openSettings rejects → banner.value.kind === "error" */ });
test("the list is rebuilt when the model changes while open and the highlight stays in range", () => {
  open(model([project("a", { commands: [cmd("c1"), cmd("c2")] })]));
  for (let i = 0; i < 20; i++) key("ArrowUp");           // somewhere near the end
  sidebar.value = model([project("a")]);
  expect(root.querySelectorAll('[role="option"][aria-selected="true"]')).toHaveLength(1);
});
test("section headings appear only for sections with entries", () => {});
```

- [ ] **Step 6: Run** — FAIL.
- [ ] **Step 7: Implement `view.ts`.** A `<dialog class="palette">` (opened with `showModal()`, closed by setting `paletteOpen` false; its `close` and `cancel` events set the signal). Inside: `<input role="combobox" aria-expanded="true" aria-controls=… aria-autocomplete="list" aria-label="Actions">`, a `<div role="listbox">` with `.palette-heading` elements and `<div role="option" id=…>` entries (verb, label, hint or status mark), `.palette-empty`, and a footer with "↑↓ navigate", "↵ execute", "esc close". The shortcut listener is on `window` with `{ capture: true }`, calls `preventDefault()` and `stopPropagation()`, and is ignored when `document.querySelector("dialog[open]:not(.palette)")` matches. A backdrop click is a `click` whose target is the dialog itself. Run an entry with `Promise.resolve().then(entry.run).catch(...)` into `banner`, after closing.
- [ ] **Step 8: Styles** from the frame: width `min(580px, calc(100vw - 48px))`, `margin-top: 110px`, radius 14, `border: 1px solid var(--border)`, `background: var(--bg)`, `box-shadow: 0 30px 80px rgb(0 0 0 / 28%)`, padding 0; `::backdrop` `light-dark(rgb(38 35 31 / 28%), rgb(0 0 0 / 50%))`; input row 50px, 15px text, no border, bottom border on the row; options 38px, radius 8, gap 10px, selected `background: var(--hover)`; verb 500 weight, 52px wide; headings and footer 11.5px muted; listbox `max-height: 60vh; overflow: auto`.
- [ ] **Step 9: Mount** in `main.ts`: `mountPalette(shell.palette, { openAgentMenu })`. Run `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 10: Commit**

```bash
git add src/palette src/sidebar/render.ts src/main.ts src/styles.css
git commit -m "Add the action palette"
```

---

### Task 9: Detail area, terminal font, dialogs, banner, Settings

**Precondition:** `git status --short src/terminal` prints nothing. If it lists files, stop and ask the user to commit their link work.

**Files:**
- Modify: `src/terminal/view.ts`, `src/terminal/view.test.ts`, `src/styles.css`, `src/main.ts`
- Create: `src/fonts.ts`, `src/fonts.test.ts`

**Interfaces:**
- Produces: `whenFontsReady(fonts: Pick<FontFaceSet, "load"> | undefined, timeoutMs: number): Promise<void>` — resolves when `fonts.load('13px "JetBrains Mono"')` settles, on rejection, after `timeoutMs`, or at once when `fonts` is undefined. Never rejects.

- [ ] **Step 1: Write the failing tests**

```ts
// fonts.test.ts
test("resolves when the font loads", async () => { await expect(whenFontsReady({ load: async () => [] }, 1000)).resolves.toBeUndefined(); });
test("resolves when loading fails", async () => { await expect(whenFontsReady({ load: async () => { throw new Error("x"); } }, 1000)).resolves.toBeUndefined(); });
test("resolves after the timeout when loading never settles", async () => {
  vi.useFakeTimers();
  const p = whenFontsReady({ load: () => new Promise(() => undefined) }, 1500);
  vi.advanceTimersByTime(1500);
  await expect(p).resolves.toBeUndefined();
  vi.useRealTimers();
});
test("resolves at once without a FontFaceSet", async () => { await expect(whenFontsReady(undefined, 1000)).resolves.toBeUndefined(); });
```

```ts
// terminal/view.test.ts — add
test("the terminal uses JetBrains Mono and the window colours", () => {
  mount();
  const o = mocks.FakeTerminal.instances[0]!.options;
  expect(o.fontFamily).toMatch(/^"JetBrains Mono"/);
  expect(o.fontSize).toBe(13);
  expect(o.theme).toEqual({ background: "#fbfaf8", foreground: "#26231f", cursor: "#26231f" }); // light; jsdom has no dark match
});
test("the terminal is refitted once the font is ready", async () => { /* resolve the mocked whenFontsReady → fit called again, and a resize is sent only if the size changed */ });
```

- [ ] **Step 2: Run** `npx vitest run src/fonts.test.ts src/terminal` — FAIL.
- [ ] **Step 3: Implement.** `themeFor`: light `{ background: "#fbfaf8", foreground: "#26231f", cursor: "#26231f" }`, dark `{ background: "#191817", foreground: "#ebe8e3", cursor: "#ebe8e3" }`. `fontFamily`: `'"JetBrains Mono", ui-monospace, "SF Mono", Menlo, "Cascadia Mono", Consolas, "Liberation Mono", monospace'`. After `term.open(host)`, `void whenFontsReady(document.fonts, 1500).then(...)` re-runs the existing measure-and-resize path (the same one the `ResizeObserver` uses). Nothing else in the attach / resize / reconnect logic changes.
- [ ] **Step 4: Restyle in `styles.css`,** behaviour untouched:
  - `.note-editor`: `font: 13px/1.55 var(--font-mono)`, `background: var(--bg)`, `color: var(--text)`, padding `16px 22px`.
  - `.term-host` padding `8px 14px`; `.term-bar` top border `var(--border)`, buttons styled like the header buttons; `.term-mismatch` on `var(--bg)`.
  - Empty state: when nothing is selected, `#detail` shows "Select something from the sidebar." centred in `var(--muted)`. Add a `<p class="detail-empty">` in `main.ts`, shown by an effect on `selected` (`hidden` when a row is selected).
  - `.banner`: under the header; error `light-dark(#f6dcd8, #4a2420)` with text `light-dark(#7a1f1f, #f3c9c4)`, notice `light-dark(#dde8f3, #1f3347)` with text `light-dark(#1f4a7a, #c5dcf2)`; bottom border `var(--border)`.
  - `.app-dialog`: radius 14, `border: 1px solid var(--border)`, `background: var(--bg)`, `color: var(--text)`, the palette's shadow and `::backdrop`; inputs 30px high, radius 7, `border: 1px solid var(--border)`, `background: var(--bg-side)`; buttons like the header buttons, the confirming button filled (`background: var(--text); color: var(--bg)`).
  - `#settings` and `.settings-row` on the tokens; `.toggle:checked` `background: var(--green)`; `.settings-error` `color: var(--warn)`.
  - Remove every remaining system colour keyword (`GrayText`, `Canvas`, `CanvasText`, `Highlight`) and hard-coded hex outside `tokens.css` and the banner rules above: `grep -nE "GrayText|Canvas|Highlight" src/styles.css` prints nothing.
- [ ] **Step 5: Run** `npx vitest run && npx tsc --noEmit` — PASS.
- [ ] **Step 6: Commit**

```bash
git add src/fonts.ts src/fonts.test.ts src/terminal/view.ts src/terminal/view.test.ts src/styles.css src/main.ts
git commit -m "Restyle the detail area, dialogs, banner and Settings"
```

---

### Task 10: Whole-app check

**Files:** none new; fixes go to the file that owns the problem.

- [ ] **Step 1:** `npx vitest run && npx tsc --noEmit && npx vite build` — all pass. `cargo test -p mothership-app` (or the crate name in `src-tauri/Cargo.toml`) — passes, unchanged.
- [ ] **Step 2:** `npm run app:dev` and walk this list in light and dark (switch the system appearance while the app is open):
  - window buttons inside the rail; window drags by rail top, sidebar header and header bar; buttons in the header still click
  - rail: switch projects, running dot, right-click menu, "+" adds a project
  - sidebar: all four groups, add/rename/delete, drag reorder, keyboard Up/Down/Enter, Shift+F10 menu, unsaved-note dot
  - menu-bar ⌘1…⌘9 switch projects
  - header text for an agent, a command, a note, and nothing selected
  - slideout: open, Run, Stop, Stop all, Close, Escape, state remembered after restart
  - palette: ⌘K with the terminal focused, type, arrows, Enter, Escape; ⌘K again closes; not over a New Note dialog
  - terminal text is JetBrains Mono, columns line up, resizing the window still reflows; quit and reopen keeps sessions
  - Settings window and a confirmation dialog match the palette
  - at 700×400 nothing overlaps or is cut off without a scrollbar
  - with Reduce Motion on, the slideout appears without sliding
- [ ] **Step 3:** Check contrast of `--muted` on `--bg`, `--bg-side` and `--bg-rail` in both themes and of `--green-text` on `--bg-side`; darken or lighten the token in `tokens.css` until each is at least 4.5:1.
- [ ] **Step 4:** Commit any fixes, each with its own message naming what was wrong.

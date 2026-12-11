# UI redesign (Round 2): design

Source: the "2a Combined" (light) and "2b Combined Dark" frames of the Mothership Redesign canvas,
https://claude.ai/artifact/JZn2a1h2zQF7gLM1fdxyvb. Where this document and the frames disagree on
layout, sizes or colours, the frames win; where the frames show something this document drops, this
document wins.

## Intent

The app works but looks plain: system fonts and colours, one grey tree. The user wants it prettier
and more modern. This rebuilds the main window's chrome around the terminal to match the Round 2
direction. It is a change of looks and layout, not of what the app can do.

## Goals

- The Round 2 layout: a **project rail**, a **sidebar for one project**, a **header bar**, a
  **Processes slideout**, and a **⌘K action palette**.
- The warm light and dark palettes from the frames, following the system setting as today.
- Geist for the interface and JetBrains Mono for the terminal, paths and key hints.
- Everything the app does today is still reachable: notes, other sessions, the banner, the
  folder-missing warning, drag reordering, keyboard navigation, native context menus, the menu-bar
  project shortcuts.
- Dialogs and the Settings window use the same colours and fonts, so nothing looks left behind.

## Non-goals

- Uptime, ports and log tails in the Processes cards; the git branch under the project name; the
  "Update ready · Restart" link. The app has no data for these. Cards are built so they can be added
  later.
- Tabs, split panes, an in-app light/dark switch, a terminal font-size setting.
- Any change to the daemon, the protocol, `projects.json`, or the `SidebarModel` the backend sends.
- Fuzzy matching in the palette (plain substring match is enough).

## Anti-goals

- Losing a feature in the move (see the list under Goals).
- Making the terminal slower or changing how it attaches, resizes or reconnects.
- Fetching fonts or anything else from the network at runtime.
- A palette shortcut that steals a key the shell needs.
- Mouse-only controls. Everything new is a real `<button>`/`<input>`, reachable by keyboard, with a
  visible focus ring and an accessible name.

## Approaches

1. **Full Round 2 layout on the data the app already has (picked).** All five pieces, frontend
   only, plus a window-config change for the macOS title bar. Elements with no data are dropped.
2. **Full fidelity.** The same, plus daemon and backend work for uptime, log tails, branch and
   ports. About double the work for details that add little to the look; ports would be guesses.
3. **Restyle only.** Keep the tree of all projects and apply the new colours and fonts. Cheapest,
   but not the Round 2 layout.

The user picked 1.

## Design

Sections marked *(my call)* were decided by the writer, not the user.

### Window layout

```
┌────┬──────────────┬───────────────────────────────────────────┐
│ ●●●│ es           │ Claude Code  agent · es   [Actions ⌘K] [● Processes 2] │ 44px header
│[es]│ ~/code/es    ├───────────────────────────────┬───────────┤
│ mo │ Agents     + │ (banner, when there is one)   │ Running   │
│ pa │ ● Claude Code│                               │ ┌───────┐ │
│ +  │ Commands   + │ terminal or note editor       │ │● Admin■│ │ 348px
│    │ ● Admin    ■ │                               │ └───────┘ │ slideout,
│    │ ○ Box Off  ▶ │                               │ Not running│ over the
│ ⋯  │ Terminals  + │                               │ ○ Deploy Run│ detail
│    │ Notes      + │                               │           │
└────┴──────────────┴───────────────────────────────┴───────────┘
 60px     224px                    rest
```

`#app` is a three-column grid: rail, sidebar, main. Main is a column: header, banner, detail. The
slideout is positioned over the right edge of the detail area, below the header.

### Active project

A new signal `activeProject` (a project slug, the string `"other"`, or null) decides what the
sidebar shows.

- Kept in `localStorage`. At start: the stored one if it still exists, else the first project.
- Each project remembers the row last selected in it (in memory). Switching projects selects that
  row if it still exists, else the project's first row, else nothing.
- When `selected` changes to a row in a different project (from the palette), `activeProject`
  follows it.
- If the active project is removed, the first project becomes active.
- The menu-bar items `project_1` … `project_9` now set the active project. `revealProject` and the
  stored `folded` list are removed: there is nothing to fold.

### Rail

- One 38px rounded tile per project, in model order, showing the first two letters of its name in
  lower case. `title` and `aria-label` carry the full name. The active tile is inverted
  (`aria-current="true"`).
- A green dot at the tile's corner when any agent, command or terminal in the project is running
  (`runningSessionCount > 0`).
- A project whose folder is missing shows a small warning mark on its tile instead of the dot.
  *(my call)*
- Right-click, the context-menu key or Shift+F10 on a tile opens today's project menu (Rename…,
  Change Folder…, Remove…).
- A dashed "+" tile after the projects runs Add Project. The sidebar footer button is removed.
- When there are sessions outside every project, a last tile "⋯" ("Other sessions") appears. It
  makes `activeProject` `"other"`, and the sidebar then shows that one list with no group "+"
  buttons. It disappears when the list is empty. *(my call)*
- Up/Down arrows move between tiles; Enter/Space activates.

### Sidebar

- Header: project name (15px, semibold) and, under it in mono, the folder path with the home
  folder shortened to `~`. If the folder is missing, "Folder missing" in the warning colour replaces
  the path. *(my call)*
- Groups in order: Agents, Commands, Terminals, Notes. Each has a title, a "+" button (same
  behaviour as today) and its rows. Empty groups still show their title and "+".
- Rows are 30px with 7px radius. Left: the status mark. Middle: name. Right: detail text, then the
  command's start/stop button.
  - Status: hollow ring = not started, green = running, grey filled = exited, spinner = busy. Notes
    have no status mark.
  - Detail text: "Exited (code N)" as today. Notes keep the unsaved dot.
  - Selected row: white card with a soft shadow in light, `#2a2826` in dark.
- Drag reordering within a group, the row context menus, and the tree keyboard support stay as
  they are. With no project level in the tree, Left/Right do nothing.
- No projects at all: the sidebar shows "No projects yet" and an "Add Project…" button.

### Header

- Left: the selected row's name (semibold), then "`kind` · `project name`" in the muted colour.
  For a row under Other sessions: "`kind` · other". Nothing selected: the project name alone.
- Right: an **Actions** button showing the palette shortcut, and a **Processes** button showing a
  green dot and the number of running commands in the active project (no dot and no number at
  zero). The Processes button is `aria-pressed` while the slideout is open, and is hidden when
  `activeProject` is `"other"` or null.

### Processes slideout

Covers the commands of the active project only: agents and terminals are not "processes" here.
*(my call, from what the frames list)*

- 348px wide (never wider than the detail area), slides in from the right over the detail area
  with the frame's 0.22s transition; no animation under `prefers-reduced-motion`.
- Open or closed is remembered in `localStorage`. Closed by default, since it covers part of the
  terminal. *(my call; the frame shows it open)*
- Closes with its Close button, the Processes button, or Escape while focus is inside it. While
  closed it is `inert`.
- **Running**: one card per running command: green dot, name, stop button. Clicking the name
  selects that command, which shows its terminal. The card has no second section; that is where a
  log tail would go later.
- **Stop all** stops every running command in the project, with the same call the row's stop
  button makes. Hidden when nothing is running.
- **Not running**: a row per command that is not started or has exited: status mark, name, exit
  detail, and **Run**. Run is disabled when the project folder is missing.
- No commands at all: one muted line, "No commands in this project."

### Action palette

- Opens with the Actions button, or ⌘K on macOS and Ctrl+Shift+K elsewhere (Ctrl+K is kill-line in
  a shell). *(my call)* The same key closes it. The listener is on `window` in the capture phase so
  it works while the terminal has focus, and the event goes no further.
- A modal `<dialog>` 580px wide near the top of the window, over a dimmed backdrop. Escape or a
  click on the backdrop closes it, and focus returns to where it was.
- An input at the top; below it a list filtered by case-insensitive substring match on the visible
  text of each entry. Up/Down move the highlight (wrapping), Enter runs it, a click runs it. The
  first entry is highlighted whenever the list changes. Built as an ARIA combobox with a listbox.
  The list scrolls if it is taller than about 60% of the window.
- Entries, in this order:
  - **Actions** (active project): for each command, **Run** if it is not running, or **Stop** and
    **Restart** if it is; **Stop all commands** when at least one is running; **New terminal**,
    **New command…**, **New note…**, **New agent…** (opens the same agent menu or dialogs as the
    "+" buttons); then **Add project…** and **Settings…**. Run, Restart and the New entries other
    than note are left out when the project folder is missing.
  - **Go to**: every row of every project, and Other sessions, with its status mark and project
    name. Choosing one selects it (and so switches project).
- Nothing matches: "No matches".
- A footer line with the key hints from the frame.
- An action that fails reports to the banner, as everywhere else.

### Colours and type

All colours become CSS custom properties defined once with `light-dark()`, taken from the frames:

| Token | Light | Dark |
|---|---|---|
| window / detail background | `#fbfaf8` | `#191817` |
| rail background | `#e9e6e1` | `#0f0e0d` |
| sidebar and slideout background | `#f3f1ed` | `#141312` |
| border | `#e2dfd9` | `#2a2826` |
| text | `#26231f` | `#ebe8e3` |
| muted text | `#6f6a62` | `#99948c` |
| rail tile / tile text | `#dcd8d1` / `#4d4943` | `#262422` / `#b5b0a8` |
| selected row | `#ffffff` + shadow | `#2a2826` |
| hover / pressed surface | `#ece9e4` | `#262422` |
| running green (marks) | `oklch(0.62 0.16 150)` | `oklch(0.78 0.15 150)` |
| green text (Run) | `oklch(0.45 0.13 150)` | `oklch(0.78 0.15 150)` |

- The terminal theme and the note editor use the window background and text colours, so the
  detail area is one surface. Text must keep 4.5:1 contrast; adjust a muted shade if it fails.
- The banner keeps its red (error) and blue (notice) meaning, retuned to sit with the palette. It
  moves into the main column, under the header, so it never sits under the window buttons.
- Dialogs (`.app-dialog`), the terminal's bottom bar and overlays, and the Settings window are
  restyled with the same tokens, radii and fonts. Their behaviour does not change.
- Fonts: **Geist** (400/500/600) for the interface, **JetBrains Mono** (400/500/700) for the
  terminal, the note editor, paths and key hints. Both are bundled with the app from the
  `@fontsource` npm packages, with the current system stacks as fallbacks. *(my call)*
- The terminal font becomes JetBrains Mono at 13px. *(my call)* xterm measures its cell size when
  it opens, so the font must be loaded first (`document.fonts.load`) or the terminal refitted once
  fonts are ready; a failed font load must not block the terminal.

### Title bar

- **macOS**: the window uses the overlay title bar with a hidden title, so the window buttons sit
  at the top of the rail as in the frames. This goes in a macOS-only config file
  (`tauri.macos.conf.json`), which must also cover the dev config's window. The rail's top ~38px,
  the sidebar header and the empty parts of the header bar are drag regions
  (`data-tauri-drag-region`, plus the `core:window:allow-start-dragging` permission). Buttons are
  never drag regions.
- The frames draw the window buttons smaller than macOS makes them. Use `trafficLightPosition` to
  place the real ones; if they do not fit a 60px rail, widen the rail (up to 72px) rather than let
  them overlap the sidebar. Check this in the running app.
- **Windows and Linux**: the normal title bar stays; the rail has no top inset. The frontend
  learns the platform from `navigator.userAgent` and sets a class on `<html>`. *(my call)*
- The Settings window keeps its normal title bar everywhere.

### Not selected / connection states

- Nothing selected: the detail area shows a centred muted line, "Select something from the
  sidebar."
- The terminal's own overlays (not started, exited, disconnected, version mismatch) keep their
  logic and wording.

## Constraints

- Plain TypeScript with `@preact/signals-core`, as now. No UI framework, no CSS framework.
- Every function has an explicit return type.
- Each new piece (active project, rail, header, slideout, palette entries and filtering) gets
  vitest tests in the style of the existing ones, written first. Existing sidebar, menu and
  selection tests are updated for the new structure, not deleted.
- The sidebar keeps reconciling rows without touching the DOM when nothing changed.
- The uncommitted OSC 8 link work in `terminal/view.ts` and its test belongs to the user: build on
  top of it, never revert it.
- The window's minimum size stays 700×400 and must remain usable there.

## Left to the builder

- File and module layout, class names, and how `styles.css` is split.
- Exact paddings, radii and font sizes: read them from the frames.
- The retuned banner colours, the warning colour, focus-ring colour, and the exact
  `trafficLightPosition`.
- Where "last selected row per project" is kept.
- The order of work. A sensible one: tokens and fonts; layout shell and title bar; active project
  and rail; sidebar; header; slideout; palette; dialogs and Settings.

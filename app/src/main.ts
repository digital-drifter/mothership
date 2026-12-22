import "./tokens.css";
import "./styles.css";
import { effect } from "@preact/signals-core";
import { mountBanner } from "./banner";
import { mountDeck } from "./deck";
import { mountHeader } from "./header";
import { api, on } from "./ipc";
import { followAttention } from "./marks";
import { handleMenu } from "./menu";
import { flushAndReport } from "./notes/drafts";
import { listenForQuit } from "./notes/quit";
import { mountNotes } from "./notes/view";
import { mountPalette } from "./palette/view";
import { applyPlatformClass } from "./platform";
import { followActiveProject } from "./project";
import { mountRail } from "./rail";
import { dropDraftsOfGoneNotes, followSelection } from "./selection";
import { buildShell } from "./shell";
import { mountSidebar, openAgentMenu } from "./sidebar/render";
import { banner, connection, selected, sidebar } from "./state";
import { mountTerminal } from "./terminal/view";

async function start(appRoot: HTMLElement): Promise<void> {
  // First, so a quit can save the notes as early as possible; until the backend hears from this
  // listener it quits without asking.
  try {
    await listenForQuit();
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  }

  const shell = buildShell(appRoot);
  mountBanner(shell.banner);
  mountRail(shell.rail);
  mountHeader(shell.header);
  mountSidebar(shell.sidebar);
  mountDeck(shell.deck);

  // The sidebar sets `selected` from row clicks; the terminal follows it.
  const terminalRoot = document.createElement("div");
  const notesRoot = document.createElement("div");
  // Hidden whenever a row is selected, and pointer-events: none, so it never covers or
  // intercepts the terminal or the notes.
  const empty = document.createElement("p");
  empty.className = "detail-empty";
  empty.textContent = "Select something from the sidebar.";
  effect(() => {
    empty.hidden = selected.value !== null;
  });
  shell.detail.append(empty, terminalRoot, notesRoot);
  const terminal = mountTerminal(terminalRoot);
  const notes = mountNotes(notesRoot);
  const focusDetail = followSelection(terminal, notes);
  mountPalette(shell.palette, { openAgentMenu, focusDetail });
  dropDraftsOfGoneNotes();
  window.addEventListener("blur", () => void flushAndReport());

  followActiveProject();
  followAttention();

  await Promise.all([
    on("sidebar", (model) => {
      sidebar.value = model;
    }),
    on("error", (text) => {
      banner.value = { kind: "error", text };
    }),
    on("notice", (text) => {
      banner.value = { kind: "notice", text };
    }),
    on("connection", (state) => {
      connection.value = state;
    }),
    on("menu", (id) => {
      void handleMenu(id);
    }),
  ]);

  // Messages queued during setup, before the webview was listening.
  try {
    const queued = await api.getStartupMessages();
    const errors = queued.filter((m) => m.kind === "error");
    const shown = errors.length > 0 ? errors : queued;
    const first = shown[0];
    if (first) {
      banner.value = { kind: first.kind, text: shown.map((m) => m.text).join("\n") };
    }
    connection.value = await api.getConnection();
    sidebar.value = await api.getSidebar();
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  }
}

applyPlatformClass(document.documentElement, navigator.userAgent);

const appRoot = document.getElementById("app");
if (appRoot && "__TAURI_INTERNALS__" in window) {
  void start(appRoot);
} else if (appRoot) {
  mountSidebar(buildShell(appRoot).sidebar);
}

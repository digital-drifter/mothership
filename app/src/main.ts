import "./tokens.css";
import "./styles.css";
import { applyPlatformClass } from "./platform";
import { mountBanner } from "./banner";
import { handleMenu } from "./menu";
import { api, on } from "./ipc";
import { banner, connection, sidebar } from "./state";
import { dropDraftsOfGoneNotes, followSelection } from "./selection";
import { mountSidebar } from "./sidebar/render";
import { flushAndReport } from "./notes/drafts";
import { listenForQuit } from "./notes/quit";
import { mountNotes } from "./notes/view";
import { mountTerminal } from "./terminal/view";

async function start(appRoot: HTMLElement): Promise<void> {
  // First, so a quit can save the notes as early as possible; until the backend hears from this
  // listener it quits without asking.
  try {
    await listenForQuit();
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  }

  const bannerRoot = document.createElement("div");
  bannerRoot.id = "banner";
  const content = document.createElement("div");
  content.id = "content";
  const detail = document.createElement("div");
  detail.id = "detail";
  appRoot.replaceChildren(bannerRoot, content, detail);

  mountBanner(bannerRoot);
  mountSidebar(content);

  // The sidebar sets `selected` from row clicks; the terminal follows it.
  const terminalRoot = document.createElement("div");
  const notesRoot = document.createElement("div");
  detail.append(terminalRoot, notesRoot);
  const terminal = mountTerminal(terminalRoot);
  const notes = mountNotes(notesRoot);
  followSelection(terminal, notes);
  dropDraftsOfGoneNotes();
  window.addEventListener("blur", () => void flushAndReport());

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
  mountSidebar(appRoot);
}

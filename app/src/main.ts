import "./styles.css";
import { mountBanner } from "./banner";
import { handleMenu } from "./menu";
import { api, on } from "./ipc";
import { banner, connection, sidebar } from "./state";
import { followSelection } from "./selection";
import { mountSidebar } from "./sidebar/render";
import { flushAndReport } from "./notes/drafts";
import { saveBeforeQuit } from "./notes/quit";
import { mountNotes } from "./notes/view";
import { mountTerminal } from "./terminal/view";

let quitting = false;

/** Saves the notes, then quits. A second request while one is being handled is ignored. */
async function handleQuitRequest(): Promise<void> {
  if (quitting) return;
  quitting = true;
  try {
    if (await saveBeforeQuit()) await api.quit();
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  } finally {
    quitting = false;
  }
}

async function start(appRoot: HTMLElement): Promise<void> {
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
    on("quit-requested", () => {
      void handleQuitRequest();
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

const appRoot = document.getElementById("app");
if (appRoot && "__TAURI_INTERNALS__" in window) {
  void start(appRoot);
} else if (appRoot) {
  mountSidebar(appRoot);
}

import "./styles.css";
import { effect } from "@preact/signals-core";
import { mountBanner } from "./banner";
import { handleMenu } from "./menu";
import { api, on } from "./ipc";
import { banner, connection, focusNote, selected, sidebar } from "./state";
import type { ProjectSection, Row } from "./ipc";
import { mountSidebar } from "./sidebar/render";
import { flushAndReport } from "./notes/drafts";
import { mountNotes } from "./notes/view";
import { mountTerminal } from "./terminal/view";

function rowsOf(project: ProjectSection): Row[] {
  return [...project.agents, ...project.commands, ...project.terminals, ...project.notes];
}

function findRow(rows: Row[], id: string): Row | null {
  return rows.find((r) => r.id === id) ?? null;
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
  effect(() => {
    const id = selected.value;
    const model = sidebar.value;
    const row = id && model ? findRow(model.projects.flatMap(rowsOf).concat(model.other), id) : null;
    const project = row?.kind === "note" ? model?.projects.find((p) => p.notes.some((n) => n.id === row.id)) : null;
    if (row && project) {
      terminal.hide();
      notes.show({ id: row.id, project: project.slug, name: row.name });
      if (focusNote.peek() === row.id) {
        notes.focus();
        focusNote.value = null;
      }
    } else if (row) {
      notes.hide();
      terminal.show(row);
    } else {
      notes.hide();
      terminal.hide();
    }
  });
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

const appRoot = document.getElementById("app");
if (appRoot && "__TAURI_INTERNALS__" in window) {
  void start(appRoot);
} else if (appRoot) {
  mountSidebar(appRoot);
}

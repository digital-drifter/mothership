import { editCommand as commandForm, confirmAction, customAgent, pickFolder, promptText } from "../dialogs";
import { type AgentSetting, api, type ProjectSection, type Row } from "../ipc";
import { setStopping } from "../marks";
import { discard } from "../notes/drafts";
import { openRow, sectionOf, setActiveProject } from "../project";
import { banner, selected, sidebar, stopping } from "../state";

const RUNNING_WARNING = "Its process is still running and will be ended.";

/** Number of rows in the section whose process is running. */
export function runningSessionCount(section: ProjectSection): number {
  return [...section.agents, ...section.commands, ...section.terminals].filter((r) => r.state.state === "running")
    .length;
}

function isRunning(row: Row): boolean {
  return row.state.state === "running";
}

/** Runs one user action. Failures from the backend or from Tauri dialogs go to the banner. */
async function guarded(action: () => Promise<void>): Promise<void> {
  try {
    await action();
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  }
}

/** Fetches the sidebar now, so something just created can be shown without waiting for a push. */
async function refreshSidebar(): Promise<void> {
  try {
    sidebar.value = await api.getSidebar();
  } catch {
    // The next push brings it.
  }
}

/** Shows a row that was just created, with the focus in it. */
async function reveal(id: string): Promise<void> {
  await refreshSidebar();
  openRow(id);
}

export function addProject(): Promise<void> {
  return guarded(async () => {
    const path = await pickFolder();
    if (!path) return;
    const slug = await api.addProject(path);
    await refreshSidebar();
    setActiveProject(slug);
  });
}

export function renameProject(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const name = await promptText({
      title: "Rename project",
      label: "Name",
      value: section.name,
      confirm: "Rename",
    });
    if (name) await api.renameProject(section.slug, name);
  });
}

export function changeFolder(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const path = await pickFolder();
    if (path) await api.changeProjectFolder(section.slug, path);
  });
}

export function removeProject(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const note = "The folder on disk is not touched.";
    const count = section.notes.length;
    const parts = [note];
    if (runningSessionCount(section) > 0) parts.push(RUNNING_WARNING);
    if (count > 0)
      parts.push(count === 1 ? "Its note is deleted for good." : `Its ${count} notes are deleted for good.`);
    if (await confirmAction(`Remove ${section.name}?`, parts.join(" "), "Remove")) {
      await api.removeProject(section.slug);
      for (const n of section.notes) discard(n.id);
    }
  });
}

export function newCommand(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const form = await commandForm();
    if (!form) return;
    const slug = await api.addCommand(section.slug, form.name, form.run, form.directory, form.autostart);
    await refreshSidebar();
    const added = sectionOf(sidebar.peek(), section.slug)?.commands.find((c) => c.commandSlug === slug);
    if (added) openRow(added.id);
  });
}

export function editCommand(section: ProjectSection, row: Row): Promise<void> {
  return guarded(async () => {
    if (!row.commandSlug) return;
    const saved = await api.getCommand(section.slug, row.commandSlug);
    const form = await commandForm(saved);
    if (form) {
      await api.editCommand(section.slug, row.commandSlug, form.name, form.run, form.directory, form.autostart);
    }
  });
}

export function deleteCommand(section: ProjectSection, row: Row): Promise<void> {
  return guarded(async () => {
    if (!row.commandSlug) return;
    const detail = isRunning(row) ? RUNNING_WARNING : undefined;
    if (await confirmAction(`Delete ${row.name}?`, detail, "Delete")) {
      await api.deleteCommand(section.slug, row.commandSlug);
    }
  });
}

export function startCommand(section: ProjectSection, row: Row): Promise<void> {
  return guarded(async () => {
    if (row.commandSlug) await api.startCommand(section.slug, row.commandSlug);
  });
}

export function stopSession(row: Row): Promise<void> {
  return guarded(async () => {
    if (stopping.peek().has(row.id)) return;
    setStopping(row.id, true);
    try {
      await api.stopSession(row.id);
      // So the row goes straight from stopping to exited.
      await refreshSidebar();
    } finally {
      setStopping(row.id, false);
    }
  });
}

export function restartSession(row: Row): Promise<void> {
  return guarded(async () => {
    // A command is meant to be restarted; an agent or a terminal holds work that would be lost.
    if (isRunning(row) && row.kind !== "command") {
      if (!(await confirmAction(`Restart ${row.name}?`, RUNNING_WARNING, "Restart"))) return;
    }
    await api.restartSession(row.id);
  });
}

export function closeSession(row: Row): Promise<void> {
  return guarded(async () => {
    if (isRunning(row)) {
      const detail = RUNNING_WARNING;
      if (!(await confirmAction(`Close ${row.name}?`, detail, "Close"))) return;
    }
    await api.closeSession(row.id);
  });
}

export function renameSession(row: Row): Promise<void> {
  return guarded(async () => {
    const name = await promptText({
      title: "Rename",
      label: "Name",
      value: row.name,
      confirm: "Rename",
    });
    if (name) await api.renameSession(row.id, name);
  });
}

export function newAgent(section: ProjectSection, agent: AgentSetting): Promise<void> {
  return guarded(async () => {
    const name = await promptText({
      title: "New agent",
      label: "Name",
      value: agent.name,
      confirm: "Create",
    });
    if (name) await reveal(await api.newAgent(section.slug, agent.id, name));
  });
}

export function newCustomAgent(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const form = await customAgent();
    if (form) await reveal(await api.newCustomAgent(section.slug, form.name, form.run));
  });
}

export function newTerminal(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    await reveal(await api.newTerminal(section.slug));
  });
}

export function newNote(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const name = await promptText({ title: "New Note", label: "Name", confirm: "Create" });
    if (!name) return;
    await reveal(await api.addNote(section.slug, name));
  });
}

export function renameNote(section: ProjectSection, row: Row): Promise<void> {
  return guarded(async () => {
    const name = await promptText({ title: "Rename", label: "Name", value: row.name, confirm: "Rename" });
    if (name) await api.renameNote(section.slug, row.id, name);
  });
}

export function deleteNote(section: ProjectSection, row: Row): Promise<void> {
  return guarded(async () => {
    if (!(await confirmAction(`Delete ${row.name}?`, "The note's text is deleted for good.", "Delete"))) return;
    discard(row.id);
    if (selected.value === row.id) selected.value = null;
    await api.deleteNote(section.slug, row.id);
  });
}

/** Menu action ids for note rows. */
export function runNoteAction(id: string, section: ProjectSection, row: Row): Promise<void> {
  switch (id) {
    case "rename":
      return renameNote(section, row);
    case "delete":
      return deleteNote(section, row);
    default:
      return Promise.resolve();
  }
}

/** Menu action ids for command rows (see menus.ts). */
export function runCommandAction(id: string, section: ProjectSection, row: Row): Promise<void> {
  switch (id) {
    case "start":
      return startCommand(section, row);
    case "stop":
      return stopSession(row);
    case "restart":
      return restartSession(row);
    case "edit":
      return editCommand(section, row);
    case "delete":
      return deleteCommand(section, row);
    default:
      return Promise.resolve();
  }
}

/** Menu action ids for agent and terminal rows. */
export function runSessionAction(id: string, row: Row): Promise<void> {
  switch (id) {
    case "rename":
      return renameSession(row);
    case "restart":
      return restartSession(row);
    case "close":
      return closeSession(row);
    default:
      return Promise.resolve();
  }
}

export function runProjectAction(id: string, section: ProjectSection): Promise<void> {
  switch (id) {
    case "rename":
      return renameProject(section);
    case "changeFolder":
      return changeFolder(section);
    case "remove":
      return removeProject(section);
    default:
      return Promise.resolve();
  }
}

import { confirmAction, customAgent, editCommand as commandForm, pickFolder, promptText } from "../dialogs";
import { type AgentSetting, api, type ProjectSection, type Row } from "../ipc";
import { discard } from "../notes/drafts";
import { banner, focusNote, selected } from "../state";

const RUNNING_WARNING = "Its process is still running and will be ended.";

/** Number of rows in the section whose process is running. */
export function runningSessionCount(section: ProjectSection): number {
  return [...section.agents, ...section.commands, ...section.terminals].filter(
    (r) => r.state.state === "running",
  ).length;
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

export function addProject(): Promise<void> {
  return guarded(async () => {
    const path = await pickFolder();
    if (path) await api.addProject(path);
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
    if (count > 0) parts.push(count === 1 ? "Its note is deleted for good." : `Its ${count} notes are deleted for good.`);
    if (await confirmAction(`Remove ${section.name}?`, parts.join(" "), "Remove")) {
      for (const n of section.notes) discard(n.id);
      await api.removeProject(section.slug);
    }
  });
}

export function newCommand(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const form = await commandForm();
    if (form) {
      await api.addCommand(section.slug, form.name, form.run, form.directory, form.autostart);
    }
  });
}

export function editCommand(section: ProjectSection, row: Row): Promise<void> {
  return guarded(async () => {
    if (!row.commandSlug) return;
    const saved = await api.getCommand(section.slug, row.commandSlug);
    const form = await commandForm(saved);
    if (form) {
      await api.editCommand(
        section.slug,
        row.commandSlug,
        form.name,
        form.run,
        form.directory,
        form.autostart,
      );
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
  return guarded(() => api.stopSession(row.id));
}

export function restartSession(row: Row): Promise<void> {
  return guarded(() => api.restartSession(row.id));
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
    if (name) selected.value = await api.newAgent(section.slug, agent.id, name);
  });
}

export function newCustomAgent(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const form = await customAgent();
    if (form) selected.value = await api.newCustomAgent(section.slug, form.name, form.run);
  });
}

export function newTerminal(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    selected.value = await api.newTerminal(section.slug);
  });
}

export function newNote(section: ProjectSection): Promise<void> {
  return guarded(async () => {
    const name = await promptText({ title: "New Note", label: "Name", confirm: "Create" });
    if (!name) return;
    const id = await api.addNote(section.slug, name);
    // Focus is requested first: selecting runs the view update at once.
    focusNote.value = id;
    selected.value = id;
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

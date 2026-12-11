import { confirmAction } from "./dialogs";
import { api } from "./ipc";
import { saveBeforeQuit } from "./notes/quit";
import { addProject } from "./sidebar/actions";
import { revealProject } from "./sidebar/render";
import { banner, selected, sidebar } from "./state";

/** Selects the first row of the Nth project and unfolds it; an empty project is only unfolded. */
function showProject(n: number): void {
  const project = sidebar.value?.projects[n - 1];
  if (!project) return;
  revealProject(project.slug);
  const first = [...project.agents, ...project.commands, ...project.terminals, ...project.notes][0];
  if (first) selected.value = first.id;
}

async function stopAllAndQuit(): Promise<void> {
  const ok = await confirmAction(
    "Stop all sessions and quit?",
    "Every running agent, command and terminal will be ended.",
    "Stop All and Quit",
  );
  if (!ok) return;
  if (!(await saveBeforeQuit())) return;
  await api.stopAllAndQuit();
}

/** Handles a click on a native menu item, by its id. Failures go to the banner. */
export async function handleMenu(id: string): Promise<void> {
  try {
    if (id === "add_project") await addProject();
    else if (id === "settings") await api.openSettings();
    else if (id === "stop_all") await stopAllAndQuit();
    else if (/^project_[1-9]$/.test(id)) showProject(Number(id.slice(8)));
  } catch (error) {
    banner.value = { kind: "error", text: String(error) };
  }
}

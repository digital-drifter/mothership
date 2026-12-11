import { confirmAction } from "./dialogs";
import { api } from "./ipc";
import { saveBeforeQuit } from "./notes/quit";
import { setActiveProject } from "./project";
import { addProject } from "./sidebar/actions";
import { banner, sidebar } from "./state";

/** Makes the Nth project active, selecting its remembered row or its first. */
function showProject(n: number): void {
  const project = sidebar.value?.projects[n - 1];
  if (!project) return;
  setActiveProject(project.slug);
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

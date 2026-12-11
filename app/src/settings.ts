import { api } from "./ipc";
import "./tokens.css";
import "./styles.css";
import { applyPlatformClass } from "./platform";

function message(e: unknown): string {
  return typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e);
}

export async function renderSettings(root: HTMLElement): Promise<void> {
  root.replaceChildren();
  const heading = document.createElement("h1");
  heading.textContent = "Agents";
  const error = document.createElement("p");
  error.className = "settings-error";
  error.setAttribute("role", "alert");
  error.hidden = true;
  const list = document.createElement("div");
  root.append(heading, list, error);

  try {
    const { agents } = await api.getSettings();
    for (const agent of agents) {
      const row = document.createElement("label");
      row.className = "settings-row";
      const box = document.createElement("input");
      box.type = "checkbox";
      box.className = "toggle";
      box.setAttribute("role", "switch");
      box.checked = agent.enabled;
      box.addEventListener("change", () => {
        error.hidden = true;
        api.setAgentEnabled(agent.id, box.checked).catch((e: unknown) => {
          box.checked = !box.checked;
          error.textContent = message(e);
          error.hidden = false;
        });
      });
      const name = document.createElement("span");
      name.textContent = agent.name;
      row.append(name, box);
      list.append(row);
    }
  } catch (e) {
    error.textContent = message(e);
    error.hidden = false;
  }
}

applyPlatformClass(document.documentElement, navigator.userAgent);

const settingsRoot = document.getElementById("settings");
if (settingsRoot) {
  void renderSettings(settingsRoot);
}

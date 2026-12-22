import { invoke } from "@tauri-apps/api/core";
import { type EventCallback, listen, type UnlistenFn } from "@tauri-apps/api/event";

export type ItemKind = "agent" | "command" | "terminal" | "note";

export type RowState = { state: "notStarted" } | { state: "running" } | { state: "exited"; code: number | null };

export interface Row {
  id: string;
  kind: ItemKind;
  name: string;
  state: RowState;
  busy: boolean;
  commandSlug: string | null;
  /** Set only by the UI (see marks.ts): Stop was pressed and the process has not ended yet. */
  stopping?: boolean;
  /** Set only by the UI (see marks.ts): the agent went quiet while the user was elsewhere. */
  attention?: boolean;
}

export interface ProjectSection {
  slug: string;
  name: string;
  path: string;
  folderMissing: boolean;
  agents: Row[];
  commands: Row[];
  terminals: Row[];
  notes: Row[];
}

export interface SidebarModel {
  projects: ProjectSection[];
  other: Row[];
}

export interface AgentSetting {
  id: string;
  name: string;
  enabled: boolean;
}

export interface SettingsView {
  agents: AgentSetting[];
}

export interface CommandConfig {
  slug: string;
  name: string;
  run: string;
  autostart: boolean;
  directory?: string | null;
}

export interface ConnectionState {
  state: "connecting" | "connected" | "disconnected" | "versionMismatch";
  message: string;
}

export interface StartupMessage {
  kind: "error" | "notice";
  text: string;
}

export interface EventMap {
  sidebar: SidebarModel;
  error: string;
  notice: string;
  connection: ConnectionState;
  menu: string;
  "quit-requested": null;
}

export function on<E extends keyof EventMap>(event: E, callback: (payload: EventMap[E]) => void): Promise<UnlistenFn> {
  const handler: EventCallback<EventMap[E]> = (e) => callback(e.payload);
  return listen<EventMap[E]>(event, handler);
}

export const api = {
  getSidebar: (): Promise<SidebarModel> => invoke("get_sidebar"),
  getSettings: (): Promise<SettingsView> => invoke("get_settings"),
  getConnection: (): Promise<ConnectionState> => invoke("get_connection"),
  getStartupMessages: (): Promise<StartupMessage[]> => invoke("get_startup_messages"),
  setAgentEnabled: (id: string, enabled: boolean): Promise<void> => invoke("set_agent_enabled", { id, enabled }),
  addProject: (path: string): Promise<string> => invoke("add_project", { path }),
  renameProject: (slug: string, name: string): Promise<void> => invoke("rename_project", { slug, name }),
  changeProjectFolder: (slug: string, path: string): Promise<void> => invoke("change_project_folder", { slug, path }),
  removeProject: (slug: string): Promise<void> => invoke("remove_project", { slug }),
  addCommand: (project: string, name: string, run: string, directory: string, autostart: boolean): Promise<string> =>
    invoke("add_command", { project, name, run, directory, autostart }),
  editCommand: (
    project: string,
    command: string,
    name: string,
    run: string,
    directory: string,
    autostart: boolean,
  ): Promise<void> => invoke("edit_command", { project, command, name, run, directory, autostart }),
  deleteCommand: (project: string, command: string): Promise<void> => invoke("delete_command", { project, command }),
  getCommand: (project: string, command: string): Promise<CommandConfig> => invoke("get_command", { project, command }),
  startCommand: (project: string, command: string): Promise<void> => invoke("start_command", { project, command }),
  stopSession: (session: string): Promise<void> => invoke("stop_session", { session }),
  restartSession: (session: string): Promise<void> => invoke("restart_session", { session }),
  closeSession: (session: string): Promise<void> => invoke("close_session", { session }),
  renameSession: (session: string, name: string): Promise<void> => invoke("rename_session", { session, name }),
  newAgent: (project: string, agentId: string, name: string): Promise<string> =>
    invoke("new_agent", { project, agentId, name }),
  newCustomAgent: (project: string, name: string, run: string): Promise<string> =>
    invoke("new_custom_agent", { project, name, run }),
  newTerminal: (project: string): Promise<string> => invoke("new_terminal", { project }),
  reorder: (project: string, kind: ItemKind, ids: string[]): Promise<void> => invoke("reorder", { project, kind, ids }),
  reconnect: (): Promise<void> => invoke("reconnect"),
  restartDaemon: (): Promise<void> => invoke("restart_daemon"),
  openSettings: (): Promise<void> => invoke("open_settings"),
  addNote: (project: string, name: string): Promise<string> => invoke("add_note", { project, name }),
  renameNote: (project: string, note: string, name: string): Promise<void> =>
    invoke("rename_note", { project, note, name }),
  deleteNote: (project: string, note: string): Promise<void> => invoke("delete_note", { project, note }),
  readNote: (project: string, note: string): Promise<string> => invoke("read_note", { project, note }),
  writeNote: (project: string, note: string, text: string): Promise<void> =>
    invoke("write_note", { project, note, text }),
  quit: (): Promise<void> => invoke("quit"),
  quitListenerReady: (): Promise<void> => invoke("quit_listener_ready"),
  quitReceived: (): Promise<void> => invoke("quit_received"),
  stopAllAndQuit: (): Promise<void> => invoke("stop_all_and_quit"),
};

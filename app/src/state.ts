import { signal } from "@preact/signals-core";
import type { ConnectionState, SidebarModel } from "./ipc";

export interface BannerMessage {
  kind: "error" | "notice";
  text: string;
}

export const sidebar = signal<SidebarModel | null>(null);
/** The selected session id. */
export const selected = signal<string | null>(null);
export const connection = signal<ConnectionState>({ state: "connecting", message: "" });
export const banner = signal<BannerMessage | null>(null);
/** The note id whose editor should take focus once it is shown (set after creating a note). */
export const focusNote = signal<string | null>(null);
/** The active-project value for "Other sessions" (colon-prefixed so no project slug can equal it). */
export const OTHER = ":other";
/** The slug of the active project, or `OTHER`; null until a model has arrived. */
export const activeProject = signal<string | null>(null);
/** Whether the project-sessions slideout is open. */
export const deckOpen = signal(false);
/** Whether the command palette is open. */
export const paletteOpen = signal(false);

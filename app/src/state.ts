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
/** The row whose terminal or editor should take the focus once it is shown (see `openRow`). */
export const focusRow = signal<string | null>(null);
/** The active-project value for "Other sessions" (colon-prefixed so no project slug can equal it). */
export const OTHER = ":other";
/** The slug of the active project, or `OTHER`; null until a model has arrived. */
export const activeProject = signal<string | null>(null);
/** Whether the project-sessions slideout is open. */
export const deckOpen = signal(false);
/** Ids of sessions that were told to stop and have not ended yet. */
export const stopping = signal<ReadonlySet<string>>(new Set());
/** Ids of agents that went quiet while the user was looking elsewhere. */
export const attention = signal<ReadonlySet<string>>(new Set());
/** Whether the find bar over the terminal is open. */
export const findOpen = signal(false);
/** Whether the command palette is open. */
export const paletteOpen = signal(false);

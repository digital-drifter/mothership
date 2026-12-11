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

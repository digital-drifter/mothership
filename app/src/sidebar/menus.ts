import { LogicalPosition } from "@tauri-apps/api/dpi";
import { Menu } from "@tauri-apps/api/menu";
import type { AgentSetting, Row } from "../ipc";

export type MenuEntry =
  | { kind: "item"; id: string; label: string; enabled: boolean }
  | { kind: "separator" };

function item(id: string, label: string, enabled = true): MenuEntry {
  return { kind: "item", id, label, enabled };
}

export function projectMenu(): MenuEntry[] {
  return [item("rename", "Rename…"), item("changeFolder", "Change Folder…"), item("remove", "Remove…")];
}

export function noteMenu(): MenuEntry[] {
  return [item("rename", "Rename…"), item("delete", "Delete…")];
}

export function commandMenu(row: Row, opts: { folderMissing: boolean }): MenuEntry[] {
  const state = row.state.state;
  const running = state === "running";
  return [
    item("start", "Start", !running && !opts.folderMissing),
    item("stop", "Stop", running),
    item("restart", "Restart", state !== "notStarted" && !opts.folderMissing),
    item("edit", "Edit…"),
    item("delete", "Delete…"),
  ];
}

/**
 * `orphan`: the row is under "Other sessions", outside every project. A command there can't be
 * restarted (its project is gone), so only Rename and Close are offered.
 */
export function sessionMenu(
  row: Row,
  opts: { folderMissing: boolean; orphan?: boolean } = { folderMissing: false },
): MenuEntry[] {
  const canRestart = !(opts.orphan && row.kind === "command");
  return [
    item("rename", "Rename…"),
    ...(canRestart ? [item("restart", "Restart", !opts.folderMissing)] : []),
    item("close", "Close"),
  ];
}

export function agentPlusMenu(agents: AgentSetting[]): MenuEntry[] {
  return [
    ...agents.filter((a) => a.enabled).map((a) => item(`agent:${a.id}`, a.name)),
    ...(agents.some((a) => a.enabled) ? [{ kind: "separator" } as const] : []),
    item("custom", "Custom…"),
  ];
}

let current: Menu | null = null;

/**
 * Pops up a native menu and calls `onPick` with the chosen item id. The menu is not closed when
 * `popup` returns: on some platforms that returns before the item action is delivered. It is
 * closed when the next menu opens, and just after an item's action has run.
 */
export async function popup(
  entries: MenuEntry[],
  onPick: (id: string) => void,
  at?: { x: number; y: number },
): Promise<void> {
  const previous = current;
  current = null;
  await previous?.close().catch(() => undefined);
  const menu = await Menu.new({
    items: entries.map((e) =>
      e.kind === "separator"
        ? { item: "Separator" as const }
        : {
            id: e.id,
            text: e.label,
            enabled: e.enabled,
            action: () => {
              onPick(e.id);
              setTimeout(() => {
                if (current === menu) current = null;
                void menu.close().catch(() => undefined);
              }, 0);
            },
          },
    ),
  });
  current = menu;
  await menu.popup(at ? new LogicalPosition(at.x, at.y) : undefined);
}

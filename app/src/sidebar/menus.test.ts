import { describe, expect, test, vi } from "vitest";
import type { AgentSetting, Row } from "../ipc";
import { agentPlusMenu, commandMenu, noteMenu, projectMenu, sessionMenu } from "./menus";

function row(over: Partial<Row> = {}): Row {
  return {
    id: "x",
    kind: "command",
    name: "x",
    state: { state: "notStarted" },
    busy: false,
    commandSlug: "x",
    ...over,
  };
}

const labels = (items: { kind: string; label?: string }[]): (string | undefined)[] =>
  items.map((i) => (i.kind === "separator" ? "-" : i.label));

describe("menu descriptors", () => {
  test("project menu", () => {
    expect(labels(projectMenu())).toEqual(["Rename…", "Change Folder…", "Remove…"]);
  });

  test("note menu", () => {
    expect(noteMenu()).toEqual([
      { kind: "item", id: "rename", label: "Rename…", enabled: true },
      { kind: "item", id: "delete", label: "Delete…", enabled: true },
    ]);
  });

  test("command menu enables Start when stopped and Stop when running", () => {
    const stopped = commandMenu(row(), { folderMissing: false });
    expect(labels(stopped)).toEqual(["Start", "Stop", "Restart", "Edit…", "Delete…"]);
    const enabled = (items: ReturnType<typeof commandMenu>): Record<string, boolean> =>
      Object.fromEntries(
        items.flatMap((i) => (i.kind === "item" ? [[i.id, i.enabled]] : [])),
      );
    expect(enabled(stopped)).toMatchObject({ start: true, stop: false, restart: false });
    const running = commandMenu(row({ state: { state: "running" } }), { folderMissing: false });
    expect(enabled(running)).toMatchObject({ start: false, stop: true, restart: true });
  });

  test("command menu disables starting when the folder is missing", () => {
    const items = commandMenu(row(), { folderMissing: true });
    const start = items.find((i) => i.kind === "item" && i.id === "start");
    expect(start).toMatchObject({ enabled: false });
  });

  test("session menu", () => {
    expect(labels(sessionMenu(row({ kind: "agent" })))).toEqual(["Rename…", "Restart", "Close"]);
  });

  test("agent plus menu lists enabled agents, a separator, then Custom…", () => {
    const agents: AgentSetting[] = [
      { id: "claude", name: "Claude Code", enabled: true },
      { id: "codex", name: "Codex", enabled: false },
      { id: "aider", name: "Aider", enabled: true },
    ];
    const items = agentPlusMenu(agents);
    expect(labels(items)).toEqual(["Claude Code", "Aider", "-", "Custom…"]);
    expect(items[0]).toMatchObject({ id: "agent:claude" });
    expect(items[3]).toMatchObject({ id: "custom" });
  });

  test("agent plus menu with no enabled agents is only Custom…", () => {
    expect(labels(agentPlusMenu([]))).toEqual(["Custom…"]);
  });
});

describe("popup", () => {
  test("keeps the menu open after popup resolves and closes the previous one on the next", async () => {
    vi.resetModules();
    const made: { close: ReturnType<typeof vi.fn>; opts: { items: { action?: () => void }[] } }[] = [];
    vi.doMock("@tauri-apps/api/menu", () => ({
      Menu: {
        new: async (opts: { items: { action?: () => void }[] }) => {
          const menu = { opts, close: vi.fn(async () => undefined), popup: vi.fn(async () => undefined) };
          made.push(menu);
          return menu;
        },
      },
    }));
    const { popup } = await import("./menus");
    const picked = vi.fn();
    await popup([{ kind: "item", id: "a", label: "A", enabled: true }], picked);
    expect(made[0]?.close).not.toHaveBeenCalled();

    made[0]?.opts.items[0]?.action?.();
    expect(picked).toHaveBeenCalledWith("a");
    await new Promise((r) => setTimeout(r, 5));
    expect(made[0]?.close).toHaveBeenCalledTimes(1);

    await popup([{ kind: "item", id: "b", label: "B", enabled: true }], picked);
    await popup([{ kind: "item", id: "c", label: "C", enabled: true }], picked);
    expect(made[1]?.close).toHaveBeenCalledTimes(1);
    vi.doUnmock("@tauri-apps/api/menu");
  });

  test("session menu of an orphaned command has no Restart, which would fail", () => {
    const items = sessionMenu(row({ kind: "command" }), { folderMissing: false, orphan: true });
    expect(labels(items)).toEqual(["Rename…", "Close"]);
    expect(labels(sessionMenu(row({ kind: "agent" }), { folderMissing: false, orphan: true }))).toContain(
      "Restart",
    );
  });

  test("session menu disables Restart when the folder is missing", () => {
    const items = sessionMenu(row({ kind: "agent" }), { folderMissing: true });
    expect(items.find((i) => i.kind === "item" && i.id === "restart")).toMatchObject({ enabled: false });
  });
});

import { describe, expect, test } from "vitest";
import { buildShell } from "./shell";

describe("buildShell", () => {
  test("buildShell lays out rail, sidebar and main with the detail stage", () => {
    const root = document.createElement("div");
    const shell = buildShell(root);
    expect(Array.from(root.children).map((c) => c.id)).toEqual(["rail", "content", "main", "palette-root"]);
    expect(shell.header.parentElement?.id).toBe("main");
    expect(shell.banner.previousElementSibling).toBe(shell.header);
    expect(shell.deck.parentElement).toBe(shell.detail.parentElement);
    expect(shell.rail.getAttribute("aria-label")).toBe("Projects");
    const stage = shell.detail.parentElement;
    expect(stage?.id).toBe("stage");
    expect(shell.deck.parentElement).toBe(stage);
    expect(stage?.parentElement?.id).toBe("main");
  });

  test("on macOS the rail's top strip and the header are window drag regions", () => {
    const shell = buildShell(document.createElement("div"), true);
    expect(shell.rail.querySelector(".rail-drag")?.hasAttribute("data-tauri-drag-region")).toBe(true);
    expect(shell.header.hasAttribute("data-tauri-drag-region")).toBe(true);
  });

  test("elsewhere nothing is a window drag region", () => {
    const root = document.createElement("div");
    const shell = buildShell(root, false);
    expect(shell.rail.querySelector(".rail-drag")).not.toBeNull();
    expect(root.querySelector("[data-tauri-drag-region]")).toBeNull();
  });
});

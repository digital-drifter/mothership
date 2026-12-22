import { expect, test } from "vitest";
import { clipboardAction } from "./clipboard";

const windows = { mac: false, windows: true };
const linux = { mac: false, windows: false };
const mac = { mac: true, windows: false };

function press(key: string, over: KeyboardEventInit = {}): KeyboardEvent {
  return new KeyboardEvent("keydown", { key, ctrlKey: true, ...over });
}

test("Ctrl+C copies a selection on Windows, and otherwise interrupts", () => {
  expect(clipboardAction(press("c"), windows, true)).toBe("copy");
  expect(clipboardAction(press("c"), windows, false)).toBeNull();
  expect(clipboardAction(press("c"), linux, true)).toBeNull();
});

test("Ctrl+V pastes on Windows only; Ctrl+Shift+C and V work on both", () => {
  expect(clipboardAction(press("v"), windows, false)).toBe("paste");
  expect(clipboardAction(press("v"), linux, false)).toBeNull();
  for (const platform of [windows, linux]) {
    expect(clipboardAction(press("V", { shiftKey: true }), platform, false)).toBe("paste");
    expect(clipboardAction(press("C", { shiftKey: true }), platform, true)).toBe("copy");
  }
});

test("macOS, other modifiers and key releases are left alone", () => {
  expect(clipboardAction(press("c"), mac, true)).toBeNull();
  expect(clipboardAction(press("v", { altKey: true }), windows, false)).toBeNull();
  expect(clipboardAction(new KeyboardEvent("keyup", { key: "v", ctrlKey: true }), windows, false)).toBeNull();
});

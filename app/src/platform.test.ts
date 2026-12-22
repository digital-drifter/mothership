import { expect, test } from "vitest";
import { applyPlatformClass, findShortcut, isMac, paletteShortcut } from "./platform";

test("isMac reads the user agent", () => {
  expect(isMac("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15")).toBe(true);
  expect(isMac("Mozilla/5.0 (Windows NT 10.0; Win64; x64) Edg/120")).toBe(false);
});

test("applyPlatformClass sets one class", () => {
  const root = document.createElement("html");
  applyPlatformClass(root, "Macintosh");
  expect(root.className).toBe("platform-mac");
  applyPlatformClass(root, "Windows");
  expect(root.className).toBe("platform-other");
});

test("the mac shortcut is ⌘K and ignores Ctrl+K", () => {
  const s = paletteShortcut(true);
  expect(s.label).toBe("⌘K");
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", metaKey: true }))).toBe(true);
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", ctrlKey: true }))).toBe(false);
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", metaKey: true, shiftKey: true }))).toBe(false);
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", metaKey: true, altKey: true }))).toBe(false);
});

test("the other shortcut is Ctrl+Shift+K and leaves Ctrl+K to the shell", () => {
  const s = paletteShortcut(false);
  expect(s.label).toBe("Ctrl+Shift+K");
  expect(s.matches(new KeyboardEvent("keydown", { key: "K", ctrlKey: true, shiftKey: true }))).toBe(true);
  expect(s.matches(new KeyboardEvent("keydown", { key: "k", ctrlKey: true }))).toBe(false);
  expect(s.matches(new KeyboardEvent("keydown", { key: "K", ctrlKey: true, shiftKey: true, altKey: true }))).toBe(
    false,
  );
});

test("find is ⌘F, or Ctrl+Shift+F where Ctrl+F belongs to the shell", () => {
  expect(findShortcut(true).label).toBe("⌘F");
  expect(findShortcut(true).matches(new KeyboardEvent("keydown", { key: "f", metaKey: true }))).toBe(true);
  expect(findShortcut(false).label).toBe("Ctrl+Shift+F");
  expect(findShortcut(false).matches(new KeyboardEvent("keydown", { key: "f", ctrlKey: true }))).toBe(false);
});

test("the shortcut ignores key events that carry no key", () => {
  const event = new KeyboardEvent("keydown", { metaKey: true, ctrlKey: true, shiftKey: true });
  Object.defineProperty(event, "key", { value: undefined });
  expect(paletteShortcut(true).matches(event)).toBe(false);
  expect(paletteShortcut(false).matches(event)).toBe(false);
});

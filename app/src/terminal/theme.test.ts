import { describe, expect, test } from "vitest";
import { DARK_THEME, LIGHT_THEME } from "./theme";

function luminance(hex: string): number {
  const [r = 0, g = 0, b = 0] = [1, 3, 5].map((at) => {
    const c = parseInt(hex.slice(at, at + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [low = 0, high = 0] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

const NOT_TEXT = ["background", "cursorAccent", "selectionBackground"];

describe.each([
  ["light", LIGHT_THEME, ["white", "brightWhite"]],
  ["dark", DARK_THEME, ["black"]],
] as const)("the %s terminal theme", (_name, theme, faint) => {
  const colors = Object.entries(theme).filter(([key]) => !NOT_TEXT.includes(key));
  test.each(colors)("%s is readable on the background", (key, color) => {
    const least = (faint as readonly string[]).includes(key) ? 3 : 4.5;
    expect(contrast(color, theme.background)).toBeGreaterThanOrEqual(least);
  });
  test("selected text stays readable", () => {
    expect(contrast(theme.foreground, theme.selectionBackground)).toBeGreaterThanOrEqual(4.5);
  });
});

import { beforeEach, expect, test } from "vitest";
import { mountBanner } from "./banner";
import { banner } from "./state";

beforeEach(() => {
  banner.value = null;
});

test("renders the banner text and clears on dismiss", () => {
  const root = document.createElement("div");
  mountBanner(root);
  expect(root.textContent).not.toContain("boom");

  banner.value = { kind: "error", text: "boom" };
  expect(root.textContent).toContain("boom");

  const dismiss = root.querySelector<HTMLButtonElement>('button[aria-label="Dismiss"]');
  expect(dismiss).not.toBeNull();
  dismiss?.click();
  expect(banner.value).toBeNull();
  expect(root.textContent).not.toContain("boom");
});

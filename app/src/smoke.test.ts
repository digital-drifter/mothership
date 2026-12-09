import { expect, test } from "vitest";
import { mountSidebar } from "./sidebar/render";

test("renders the empty sidebar with an add project button", () => {
  const root = document.createElement("div");
  mountSidebar(root);
  expect(root.textContent).toContain("No projects yet");
  const button = root.querySelector("button");
  expect(button?.textContent).toBe("Add Project…");
});

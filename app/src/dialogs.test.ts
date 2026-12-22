import { beforeEach, expect, test, vi } from "vitest";

vi.mock("@tauri-apps/plugin-dialog", () => ({ ask: vi.fn(), open: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { ask, open } from "@tauri-apps/plugin-dialog";
import { confirmAction, customAgent, editCommand, pickFolder, promptText } from "./dialogs";

function field(label: string): HTMLInputElement {
  const el = document.querySelector<HTMLInputElement>(`input[aria-label="${label}"]`);
  if (!el) throw new Error(`no field ${label}`);
  return el;
}

function type(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function button(text: string): HTMLButtonElement {
  const b = [...document.querySelectorAll("button")].find((x) => x.textContent === text);
  if (!b) throw new Error(`no button ${text}`);
  return b;
}

function save(): void {
  document.querySelector("form")?.requestSubmit();
}

beforeEach(() => {
  document.body.innerHTML = "";
  vi.mocked(ask).mockReset();
  vi.mocked(open).mockReset();
});

test("editCommand returns trimmed values on Save and removes the dialog", async () => {
  const result = editCommand();
  type(field("Name"), "  Dev server ");
  type(field("Command"), " npm run dev ");
  type(field("Working directory"), " /tmp/x ");
  field("Start automatically").click();
  save();
  expect(await result).toEqual({
    name: "Dev server",
    run: "npm run dev",
    directory: "/tmp/x",
    autostart: true,
  });
  expect(document.querySelector("dialog")).toBeNull();
});

test("closing a dialog gives the focus back", async () => {
  const opener = document.createElement("button");
  document.body.append(opener);
  opener.focus();
  const result = promptText({ title: "T", label: "Name", confirm: "OK" });
  expect(document.activeElement).toBe(field("Name"));
  button("Cancel").click();
  await result;
  expect(document.activeElement).toBe(opener);
});

test("editCommand prefills from the initial command", async () => {
  const result = editCommand({ slug: "a", name: "A", run: "ls", autostart: true, directory: "sub" });
  expect(field("Name").value).toBe("A");
  expect(field("Command").value).toBe("ls");
  expect(field("Working directory").value).toBe("sub");
  expect(field("Start automatically").checked).toBe(true);
  button("Cancel").click();
  expect(await result).toBeNull();
});

test("editCommand resolves null on Cancel and on Escape", async () => {
  const cancelled = editCommand();
  button("Cancel").click();
  expect(await cancelled).toBeNull();
  expect(document.querySelector("dialog")).toBeNull();

  const escaped = editCommand();
  document.querySelector("dialog")?.dispatchEvent(new Event("cancel", { cancelable: true }));
  expect(await escaped).toBeNull();
  expect(document.querySelector("dialog")).toBeNull();
});

test("Save is disabled while Name or Command is empty", async () => {
  const result = editCommand();
  const saveButton = button("Save");
  expect(saveButton.disabled).toBe(true);
  type(field("Name"), "x");
  expect(saveButton.disabled).toBe(true);
  type(field("Command"), "ls");
  expect(saveButton.disabled).toBe(false);
  type(field("Name"), "   ");
  expect(saveButton.disabled).toBe(true);
  button("Cancel").click();
  await result;
});

test("Choose fills the working directory from the folder picker", async () => {
  vi.mocked(open).mockResolvedValue("/picked");
  const result = editCommand();
  button("Choose…").click();
  await vi.waitFor(() => expect(field("Working directory").value).toBe("/picked"));
  expect(open).toHaveBeenCalledWith({ directory: true, multiple: false });
  button("Cancel").click();
  await result;
});

test("promptText resolves to the trimmed typed value", async () => {
  const result = promptText({ title: "Rename", label: "Name", value: "old", confirm: "Rename" });
  expect(field("Name").value).toBe("old");
  type(field("Name"), "  new name ");
  save();
  expect(await result).toBe("new name");
});

test("promptText disables confirm when empty and resolves null on Cancel", async () => {
  const result = promptText({ title: "Rename", label: "Name", confirm: "Rename" });
  expect(button("Rename").disabled).toBe(true);
  button("Cancel").click();
  expect(await result).toBeNull();
});

test("customAgent returns name and run", async () => {
  const result = customAgent();
  type(field("Name"), "Mine");
  type(field("Command"), "mine --go");
  save();
  expect(await result).toEqual({ name: "Mine", run: "mine --go" });
});

test("confirmAction asks with a warning and returns the answer", async () => {
  vi.mocked(ask).mockResolvedValue(true);
  expect(await confirmAction("Remove X?", "It is running.", "Remove")).toBe(true);
  expect(ask).toHaveBeenCalledWith("It is running.", {
    title: "Remove X?",
    kind: "warning",
    okLabel: "Remove",
    cancelLabel: "Cancel",
  });
  vi.mocked(ask).mockResolvedValue(false);
  expect(await confirmAction("Remove X?", undefined, "Remove")).toBe(false);
  expect(vi.mocked(ask).mock.calls[1]?.[0]).toBe("Remove X?");
});

test("pickFolder returns the string or null", async () => {
  vi.mocked(open).mockResolvedValueOnce("/a");
  expect(await pickFolder()).toBe("/a");
  vi.mocked(open).mockResolvedValueOnce(null);
  expect(await pickFolder()).toBeNull();
});

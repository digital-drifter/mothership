import { ask, open } from "@tauri-apps/plugin-dialog";
import type { CommandConfig } from "./ipc";

export interface PromptOptions {
  title: string;
  label: string;
  value?: string;
  placeholder?: string;
  confirm: string;
}

export interface CommandForm {
  name: string;
  run: string;
  directory: string;
  autostart: boolean;
}

interface FieldSpec {
  label: string;
  value?: string;
  placeholder?: string;
  required: boolean;
  /** Adds a "Choose…" button that fills this field from the folder picker. */
  folder?: boolean;
}

function fieldRow(spec: FieldSpec): { row: HTMLLabelElement; input: HTMLInputElement } {
  const row = document.createElement("label");
  row.className = "dialog-field";
  const caption = document.createElement("span");
  caption.textContent = spec.label;
  const input = document.createElement("input");
  input.type = "text";
  input.setAttribute("aria-label", spec.label);
  input.value = spec.value ?? "";
  if (spec.placeholder) input.placeholder = spec.placeholder;
  if (!spec.folder) row.append(caption, input);
  else {
    const choose = document.createElement("button");
    choose.type = "button";
    choose.textContent = "Choose…";
    choose.addEventListener("click", () => {
      void pickFolder().then((picked) => {
        if (picked !== null) {
          input.value = picked;
          input.dispatchEvent(new Event("input", { bubbles: true }));
        }
      });
    });
    const line = document.createElement("span");
    line.className = "dialog-line";
    line.append(input, choose);
    row.append(caption, line);
  }
  return { row, input };
}

/**
 * Shows a modal `<dialog>` form. `build` adds the fields to the form and returns the inputs
 * that must be non-empty plus a function reading the result. Resolves null on Cancel/Escape.
 */
function showForm<T>(
  title: string,
  confirm: string,
  build: (form: HTMLFormElement) => { required: HTMLInputElement[]; read: () => T },
): Promise<T | null> {
  return new Promise((resolve) => {
    const opener = document.activeElement;
    const dialog = document.createElement("dialog");
    dialog.className = "app-dialog";
    const form = document.createElement("form");
    form.method = "dialog";
    const heading = document.createElement("h2");
    heading.textContent = title;
    form.append(heading);
    const { required, read } = build(form);

    const buttons = document.createElement("div");
    buttons.className = "dialog-buttons";
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.textContent = "Cancel";
    const submit = document.createElement("button");
    submit.type = "submit";
    submit.textContent = confirm;
    buttons.append(cancel, submit);
    form.append(buttons);
    dialog.append(form);

    let done = false;
    const finish = (value: T | null): void => {
      if (done) return;
      done = true;
      dialog.close();
      dialog.remove();
      if (opener instanceof HTMLElement && opener.isConnected) opener.focus();
      resolve(value);
    };
    const refresh = (): void => {
      submit.disabled = required.some((input) => input.value.trim() === "");
    };
    form.addEventListener("input", refresh);
    form.addEventListener("submit", (e) => {
      e.preventDefault();
      if (!submit.disabled) finish(read());
    });
    cancel.addEventListener("click", () => finish(null));
    dialog.addEventListener("cancel", (e) => {
      e.preventDefault();
      finish(null);
    });

    refresh();
    document.body.append(dialog);
    dialog.showModal();
    required[0]?.focus();
  });
}

export function promptText(opts: PromptOptions): Promise<string | null> {
  return showForm(opts.title, opts.confirm, (form) => {
    const { row, input } = fieldRow({
      label: opts.label,
      value: opts.value,
      placeholder: opts.placeholder,
      required: true,
    });
    form.append(row);
    return { required: [input], read: () => input.value.trim() };
  });
}

export function editCommand(initial?: CommandConfig): Promise<CommandForm | null> {
  return showForm(initial ? "Edit command" : "New command", "Save", (form) => {
    const name = fieldRow({ label: "Name", value: initial?.name, required: true });
    const run = fieldRow({
      label: "Command",
      value: initial?.run,
      placeholder: "npm run dev",
      required: true,
    });
    const directory = fieldRow({
      label: "Working directory",
      value: initial?.directory ?? "",
      placeholder: "Project folder",
      required: false,
      folder: true,
    });
    const autoRow = document.createElement("label");
    autoRow.className = "dialog-check";
    const auto = document.createElement("input");
    auto.type = "checkbox";
    auto.setAttribute("aria-label", "Start automatically");
    auto.checked = initial?.autostart ?? false;
    autoRow.append(auto, " Start automatically");
    const note = document.createElement("p");
    note.className = "dialog-note";
    note.textContent = "Changes to the command take effect on the next Start or Restart.";
    form.append(name.row, run.row, directory.row, autoRow, note);
    return {
      required: [name.input, run.input],
      read: () => ({
        name: name.input.value.trim(),
        run: run.input.value.trim(),
        directory: directory.input.value.trim(),
        autostart: auto.checked,
      }),
    };
  });
}

export function customAgent(): Promise<{ name: string; run: string } | null> {
  return showForm("Custom agent", "Save", (form) => {
    const name = fieldRow({ label: "Name", required: true });
    const run = fieldRow({ label: "Command", placeholder: "claude --continue", required: true });
    form.append(name.row, run.row);
    return {
      required: [name.input, run.input],
      read: () => ({ name: name.input.value.trim(), run: run.input.value.trim() }),
    };
  });
}

export function confirmAction(message: string, detail: string | undefined, okLabel: string): Promise<boolean> {
  return ask(detail ?? message, {
    title: message,
    kind: "warning",
    okLabel,
    cancelLabel: "Cancel",
  });
}

export async function pickFolder(): Promise<string | null> {
  const picked = await open({ directory: true, multiple: false });
  return typeof picked === "string" ? picked : null;
}

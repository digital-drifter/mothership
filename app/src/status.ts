import type { Row } from "./ipc";

export function statusOf(row: Row): { cls: string; label: string } {
  if (row.busy) return { cls: "spinner", label: "Working" };
  switch (row.state.state) {
    case "running":
      return { cls: "dot running", label: "Running" };
    case "exited":
      return {
        cls: "dot exited",
        label: row.state.code === null ? "Exited" : `Exited (code ${row.state.code})`,
      };
    default:
      return { cls: "dot not-started", label: "Not started" };
  }
}

/** Makes `mark` show the row's status. */
export function setStatus(mark: HTMLElement, row: Row): void {
  const { cls, label } = statusOf(row);
  mark.className = `status ${cls}`;
  mark.setAttribute("role", "img");
  mark.setAttribute("aria-label", label);
  mark.title = label;
}

/** The row's status mark: a dot (or a spinner while busy) named by its label. */
export function statusMark(row: Row): HTMLElement {
  const mark = document.createElement("span");
  setStatus(mark, row);
  return mark;
}

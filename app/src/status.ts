import type { Row } from "./ipc";

/** Codes of a program that ended because it was asked to: Ctrl-C and SIGTERM, on Unix and Windows. */
const STOPPED_CODES = [130, 143, -1073741510];

function failed(code: number | null): boolean {
  return code !== null && code !== 0 && !STOPPED_CODES.includes(code);
}

export function statusOf(row: Row): { cls: string; label: string } {
  if (row.stopping) return { cls: "spinner", label: "Stopping" };
  if (row.busy) return { cls: "spinner", label: "Working" };
  if (row.attention) return { cls: "dot attention", label: "Waiting for you" };
  switch (row.state.state) {
    case "running":
      return { cls: "dot running", label: "Running" };
    case "exited":
      return {
        cls: failed(row.state.code) ? "dot failed" : "dot exited",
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

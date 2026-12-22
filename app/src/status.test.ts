import { describe, expect, test } from "vitest";
import type { Row } from "./ipc";
import { statusMark, statusOf } from "./status";

function row(over: Partial<Row> = {}): Row {
  return { id: "r", kind: "agent", name: "r", state: { state: "running" }, busy: false, commandSlug: null, ...over };
}

describe("statusOf", () => {
  test("a busy row is working, whatever its state", () => {
    expect(statusOf(row({ busy: true, state: { state: "exited", code: 1 } }))).toEqual({
      cls: "spinner",
      label: "Working",
    });
  });

  test("a running row", () => {
    expect(statusOf(row())).toEqual({ cls: "dot running", label: "Running" });
  });

  test("an exited row with a code shows the code", () => {
    expect(statusOf(row({ state: { state: "exited", code: 2 } }))).toEqual({
      cls: "dot failed",
      label: "Exited (code 2)",
    });
  });

  test.each([0, 130, 143, -1073741510])("code %i is not a failure", (code) => {
    expect(statusOf(row({ state: { state: "exited", code } })).cls).toBe("dot exited");
  });

  test("a stopping row, and an agent waiting for the user", () => {
    expect(statusOf(row({ stopping: true, busy: true }))).toEqual({ cls: "spinner", label: "Stopping" });
    expect(statusOf(row({ attention: true }))).toEqual({ cls: "dot attention", label: "Waiting for you" });
  });

  test("an exited row without a code", () => {
    expect(statusOf(row({ state: { state: "exited", code: null } }))).toEqual({ cls: "dot exited", label: "Exited" });
  });

  test("a row that has not started", () => {
    expect(statusOf(row({ state: { state: "notStarted" } }))).toEqual({ cls: "dot not-started", label: "Not started" });
  });
});

describe("statusMark", () => {
  test("is an image named by its label", () => {
    const mark = statusMark(row({ state: { state: "exited", code: 3 } }));
    expect(mark.tagName).toBe("SPAN");
    expect(mark.className).toBe("status dot failed");
    expect(mark.getAttribute("role")).toBe("img");
    expect(mark.getAttribute("aria-label")).toBe("Exited (code 3)");
    expect(mark.title).toBe("Exited (code 3)");
  });
});

import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { Row } from "./ipc";
import { followAttention, MIN_BUSY_MS, markRow } from "./marks";
import { attention, selected, sidebar, stopping } from "./state";

const agent: Row = {
  id: "g",
  kind: "agent",
  name: "g",
  state: { state: "running" },
  busy: false,
  commandSlug: null,
};

let now = 0;
let focused = true;
let stop: () => void = () => undefined;

function show(over: Partial<Row>): void {
  sidebar.value = { projects: [], other: [{ ...agent, ...over }] };
}

function work(ms: number): void {
  show({ busy: true });
  now += ms;
  show({ busy: false });
}

beforeEach(() => {
  sidebar.value = null;
  selected.value = null;
  attention.value = new Set();
  stopping.value = new Set();
  focused = true;
  vi.spyOn(document, "hasFocus").mockImplementation(() => focused);
  stop = followAttention(() => now);
});

afterEach(() => {
  stop();
  vi.restoreAllMocks();
});

test("an agent that goes quiet unseen is marked until it is selected", () => {
  work(MIN_BUSY_MS);
  expect(markRow(agent).attention).toBe(true);
  selected.value = "g";
  expect(attention.value.size).toBe(0);
});

test("a short redraw does not count as work", () => {
  work(MIN_BUSY_MS - 1);
  expect(attention.value.size).toBe(0);
});

test("the agent being looked at is not marked, unless the window is in the background", () => {
  selected.value = "g";
  work(MIN_BUSY_MS);
  expect(attention.value.size).toBe(0);
  focused = false;
  work(MIN_BUSY_MS);
  expect(attention.value.has("g")).toBe(true);
  focused = true;
  window.dispatchEvent(new Event("focus"));
  expect(attention.value.size).toBe(0);
});

test("the mark goes when the agent works again or ends", () => {
  work(MIN_BUSY_MS);
  show({ busy: true });
  expect(attention.value.size).toBe(0);
  now += MIN_BUSY_MS;
  show({ busy: false });
  expect(attention.value.has("g")).toBe(true);
  show({ state: { state: "exited", code: 0 } });
  expect(attention.value.size).toBe(0);
});

test("only a running session shows as stopping", () => {
  stopping.value = new Set(["g"]);
  expect(markRow(agent).stopping).toBe(true);
  expect(markRow({ ...agent, state: { state: "exited", code: 0 } }).stopping).toBeUndefined();
});

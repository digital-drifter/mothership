import { beforeEach, describe, expect, test } from "vitest";
import { attachTreeKeys } from "./tree-keys";

let root: HTMLElement;
let opened: HTMLElement[] = [];

function press(el: HTMLElement, key: string, init: KeyboardEventInit = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  el.dispatchEvent(event);
  return event;
}

beforeEach(() => {
  opened = [];
  document.body.replaceChildren();
  root = document.createElement("div");
  root.setAttribute("role", "tree");
  root.innerHTML = `
    <details class="project" open id="p1">
      <summary role="treeitem" id="s1">One</summary>
      <ul><li><div class="row" role="treeitem" id="r1">a</div></li>
          <li><div class="row" role="treeitem" id="r2">b</div></li></ul>
    </details>
    <details class="project" id="p2">
      <summary role="treeitem" id="s2">Two</summary>
      <ul><li><div class="row" role="treeitem" id="r3">c</div></li></ul>
    </details>`;
  document.body.append(root);
  attachTreeKeys(root, { onMenu: (item) => opened.push(item) });
});

const el = (id: string): HTMLElement => document.getElementById(id) as HTMLElement;

describe("tree keys", () => {
  test("ArrowDown moves focus to the next treeitem", () => {
    el("s1").focus();
    press(el("s1"), "ArrowDown");
    expect(document.activeElement).toBe(el("r1"));
  });

  test("ArrowDown skips rows inside a folded project", () => {
    el("r2").focus();
    press(el("r2"), "ArrowDown");
    expect(document.activeElement).toBe(el("s2"));
    press(el("s2"), "ArrowDown");
    expect(document.activeElement).toBe(el("s2"));
  });

  test("ArrowLeft on a row moves focus to its project summary", () => {
    el("r2").focus();
    press(el("r2"), "ArrowLeft");
    expect(document.activeElement).toBe(el("s1"));
  });

  test("ArrowLeft on an open summary folds it, ArrowRight unfolds then enters", () => {
    el("s1").focus();
    press(el("s1"), "ArrowLeft");
    expect((el("p1") as HTMLDetailsElement).open).toBe(false);
    press(el("s1"), "ArrowRight");
    expect((el("p1") as HTMLDetailsElement).open).toBe(true);
    press(el("s1"), "ArrowRight");
    expect(document.activeElement).toBe(el("r1"));
  });

  test("Home and End jump to the first and last visible item", () => {
    el("r1").focus();
    press(el("r1"), "End");
    expect(document.activeElement).toBe(el("s2"));
    press(el("s2"), "Home");
    expect(document.activeElement).toBe(el("s1"));
  });

  test("Enter on a row clicks it", () => {
    let clicked = 0;
    el("r1").addEventListener("click", () => clicked++);
    el("r1").focus();
    press(el("r1"), "Enter");
    expect(clicked).toBe(1);
  });

  test("roving tabindex: only the focused item is tabbable", () => {
    el("s1").focus();
    press(el("s1"), "ArrowDown");
    const tabbable = Array.from(root.querySelectorAll('[role="treeitem"]')).filter(
      (e) => e.getAttribute("tabindex") === "0",
    );
    expect(tabbable).toEqual([el("r1")]);
  });

  test("Shift+F10 and the context-menu key call onMenu and are consumed", () => {
    el("r1").focus();
    expect(press(el("r1"), "ContextMenu").defaultPrevented).toBe(true);
    expect(press(el("r1"), "F10", { shiftKey: true }).defaultPrevented).toBe(true);
    expect(press(el("r1"), "F10").defaultPrevented).toBe(false);
    expect(opened).toEqual([el("r1"), el("r1")]);
  });
});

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
    <div class="project" data-id="p1">
      <ul><li><div class="row" role="treeitem" tabindex="-1" id="r1">a</div></li>
          <li><div class="row" role="treeitem" tabindex="-1" id="r2">b</div></li></ul>
      <ul><li><div class="row" role="treeitem" tabindex="-1" id="r3">c</div></li></ul>
    </div>`;
  document.body.append(root);
  attachTreeKeys(root, { onMenu: (item) => opened.push(item) });
});

const el = (id: string): HTMLElement => document.getElementById(id) as HTMLElement;

describe("tree keys", () => {
  test("ArrowDown moves focus to the next treeitem, across groups", () => {
    el("r1").focus();
    press(el("r1"), "ArrowDown");
    expect(document.activeElement).toBe(el("r2"));
    press(el("r2"), "ArrowDown");
    expect(document.activeElement).toBe(el("r3"));
    press(el("r3"), "ArrowDown");
    expect(document.activeElement).toBe(el("r3"));
  });

  test("ArrowUp moves focus to the previous treeitem and stops at the first", () => {
    el("r2").focus();
    press(el("r2"), "ArrowUp");
    expect(document.activeElement).toBe(el("r1"));
    press(el("r1"), "ArrowUp");
    expect(document.activeElement).toBe(el("r1"));
  });

  test("Left and Right on a row do nothing and do not throw", () => {
    el("r2").focus();
    let left: KeyboardEvent | undefined;
    let right: KeyboardEvent | undefined;
    expect(() => {
      left = press(el("r2"), "ArrowLeft");
      right = press(el("r2"), "ArrowRight");
    }).not.toThrow();
    expect(document.activeElement).toBe(el("r2"));
    expect(left?.defaultPrevented).toBe(false);
    expect(right?.defaultPrevented).toBe(false);
  });

  test("Home and End jump to the first and last item", () => {
    el("r2").focus();
    press(el("r2"), "End");
    expect(document.activeElement).toBe(el("r3"));
    press(el("r3"), "Home");
    expect(document.activeElement).toBe(el("r1"));
  });

  test("Enter and Space on a row click it", () => {
    let clicked = 0;
    el("r1").addEventListener("click", () => clicked++);
    el("r1").focus();
    expect(press(el("r1"), "Enter").defaultPrevented).toBe(true);
    expect(press(el("r1"), " ").defaultPrevented).toBe(true);
    expect(clicked).toBe(2);
  });

  test("roving tabindex: only the focused item is tabbable", () => {
    el("r1").focus();
    press(el("r1"), "ArrowDown");
    const tabbable = Array.from(root.querySelectorAll('[role="treeitem"]')).filter(
      (e) => e.getAttribute("tabindex") === "0",
    );
    expect(tabbable).toEqual([el("r2")]);
  });

  test("Shift+F10 and the context-menu key call onMenu and are consumed", () => {
    el("r1").focus();
    expect(press(el("r1"), "ContextMenu").defaultPrevented).toBe(true);
    expect(press(el("r1"), "F10", { shiftKey: true }).defaultPrevented).toBe(true);
    expect(press(el("r1"), "F10").defaultPrevented).toBe(false);
    expect(opened).toEqual([el("r1"), el("r1")]);
  });
});

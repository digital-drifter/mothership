import { expect, test } from "vitest";
import { orderFromList } from "./drag";

test("orderFromList reads ids in DOM order", () => {
  const list = document.createElement("ul");
  for (const id of ["c", "a", "b"]) {
    const li = document.createElement("li");
    li.dataset.id = id;
    list.append(li);
  }
  expect(orderFromList(list)).toEqual(["c", "a", "b"]);
});

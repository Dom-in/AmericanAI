import { expect, it } from "vitest";
import { splitPinned } from "./pins";

const row = (employee_id: string) => ({ employee_id });

it("puts pinned rows first in pin order and leaves the rest as it was", () => {
  const rows = [row("a"), row("b"), row("c"), row("d")];
  const got = splitPinned(rows, ["d", "gone", "b"]);
  expect(got.pinned).toEqual([row("d"), row("b")]);
  expect(got.rest).toEqual([row("a"), row("c")]);
});

it("changes nothing without pins", () => {
  const rows = [row("a")];
  expect(splitPinned(rows, [])).toEqual({ pinned: [], rest: rows });
});

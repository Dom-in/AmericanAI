import { expect, it, vi } from "vitest";
import { keyed } from "./keyed";

it("keeps values apart and tells listeners about real changes only", () => {
  const store = keyed<string>();
  const heard = vi.fn();
  const stop = store.subscribe(heard);
  store.set("ada", "one");
  store.set("ada", "one");
  store.set("bo", null);
  expect(heard).toHaveBeenCalledTimes(1);
  expect([store.get("ada"), store.get("bo")]).toEqual(["one", null]);
  store.set("ada", null);
  expect(store.get("ada")).toBeNull();
  stop();
  store.set("ada", "two");
  expect(heard).toHaveBeenCalledTimes(2);
});

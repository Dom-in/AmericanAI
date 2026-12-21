/** Toasts that stop being true are taken away by id; the emergency stop's notice is one. */
import { describe, expect, it } from "vitest";
import { isStopNotice } from "./queries";
import { dismissToast, toast, toastLifetime } from "./toast";

describe("toasts", () => {
  it("can be taken away by the id toast() returns", () => {
    const first = toast("error", "One");
    const second = toast("error", "Two");
    expect(second).not.toBe(first);
    expect(toastLifetime("error"), "errors stay until dismissed").toBeNull();
    dismissToast(first);
    dismissToast(second);
  });

  it("knows the emergency stop's notice, and only that one", () => {
    expect(isStopNotice({ title: "Emergency stop activated" })).toBe(true);
    expect(isStopNotice({ title: "Budget exceeded" })).toBe(false);
  });
});

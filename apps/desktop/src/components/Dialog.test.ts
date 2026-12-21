import { describe, expect, it, vi } from "vitest";
import { cancelDialog } from "./Dialog";

describe("Escape in a dialog", () => {
  const outer = new EventTarget();
  const inner = new EventTarget();
  const event = (target: EventTarget) => ({ target, currentTarget: outer as EventTarget & Element, preventDefault: vi.fn() });

  it("closes the dialog it was pressed in", () => {
    const onClose = vi.fn();
    const e = event(outer);
    cancelDialog(e, onClose);
    expect(onClose).toHaveBeenCalledOnce();
    expect(e.preventDefault).toHaveBeenCalledOnce();
  });

  it("leaves the dialog behind it open", () => {
    const onClose = vi.fn();
    cancelDialog(event(inner), onClose);
    expect(onClose).not.toHaveBeenCalled();
  });
});

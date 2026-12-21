import { describe, expect, it, vi } from "vitest";
import { queryKeys } from "@/lib/events";
import { followCommunication } from "./data";

const client = () => ({ invalidateQueries: vi.fn(() => Promise.resolve()) });
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe("the Communication page follows what is written", () => {
  it("reads again when it opens: employees wrote while it was closed", async () => {
    const c = client();
    const stop = followCommunication(c, () => Promise.resolve(() => undefined));
    await settle();
    expect(c.invalidateQueries).toHaveBeenCalledWith({ queryKey: queryKeys.communication });
    stop();
  });

  it("reads again when something is written, and stops when the page closes", async () => {
    vi.useFakeTimers();
    const c = client();
    let changed = () => undefined as void;
    const unlisten = vi.fn();
    const stop = followCommunication(c, (f) => ((changed = f), Promise.resolve(unlisten)));
    await vi.advanceTimersByTimeAsync(2000);
    c.invalidateQueries.mockClear();
    changed();
    await vi.advanceTimersByTimeAsync(2000);
    expect(c.invalidateQueries).toHaveBeenCalledTimes(1);
    stop();
    expect(unlisten).toHaveBeenCalledTimes(1);
    changed();
    await vi.advanceTimersByTimeAsync(2000);
    expect(c.invalidateQueries).toHaveBeenCalledTimes(1);
    vi.useRealTimers();
  });

  it("does not keep listening when the page closed before the listening began", async () => {
    const c = client();
    const unlisten = vi.fn();
    followCommunication(c, () => Promise.resolve(unlisten))();
    await settle();
    expect(unlisten).toHaveBeenCalledTimes(1);
    expect(c.invalidateQueries).not.toHaveBeenCalled();
  });
});

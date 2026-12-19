import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { rewindApi } from "./api-rewind";

describe("rewind commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take", async () => {
    await rewindApi.preview("r1", 2);
    expect(invoke).toHaveBeenLastCalledWith("run_rewind_preview", { runId: "r1", toStep: 2 });
    const request = { run_id: "r1", to_step: 2, instruction: "Try again", force: false, resume: true };
    await rewindApi.rewind(request);
    expect(invoke).toHaveBeenLastCalledWith("run_rewind", { request });
    await rewindApi.branches("r1");
    expect(invoke).toHaveBeenLastCalledWith("run_rewinds", { runId: "r1" });
  });
});

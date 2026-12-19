import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { pausesApi, type PauseScope } from "./api-pauses";

const sales: PauseScope = { kind: "department", id: "d-sales" };
const ada: PauseScope = { kind: "employee", id: "e-ada" };

describe("pause commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take", async () => {
    await pausesApi.pause(sales, "Budget review");
    expect(invoke).toHaveBeenLastCalledWith("org_pause", { scope: { kind: "department", id: "d-sales" }, reason: "Budget review" });
    await pausesApi.resume(ada, null);
    expect(invoke).toHaveBeenLastCalledWith("org_resume", { scope: { kind: "employee", id: "e-ada" }, note: null });
    await pausesApi.activePauses("c1");
    expect(invoke).toHaveBeenLastCalledWith("org_active_pauses", { companyId: "c1" });
    await pausesApi.pausedEmployees("c1");
    expect(invoke).toHaveBeenLastCalledWith("org_paused_employees", { companyId: "c1" });
    await pausesApi.history("c1", 20);
    expect(invoke).toHaveBeenLastCalledWith("org_pause_history", { companyId: "c1", limit: 20 });
    await pausesApi.held("c1");
    expect(invoke).toHaveBeenLastCalledWith("work_held", { companyId: "c1" });
  });
});


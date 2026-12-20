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
    const rules = { timer_enabled: true, timer_interval_minutes: 60, cooldown_seconds: 30, max_concurrent_runs: 1 };
    await pausesApi.wakeRules("e-ada");
    expect(invoke).toHaveBeenLastCalledWith("employee_wake_rules", { employeeId: "e-ada" });
    await pausesApi.setWakeRules("e-ada", rules);
    expect(invoke).toHaveBeenLastCalledWith("employee_wake_rules_set", { employeeId: "e-ada", rules });
    await pausesApi.quietThresholds("c1");
    expect(invoke).toHaveBeenLastCalledWith("company_quiet_thresholds", { companyId: "c1" });
    await pausesApi.setQuietThresholds("c1", { amber_minutes: 5, red_minutes: 15 });
    expect(invoke).toHaveBeenLastCalledWith("company_quiet_thresholds_set", { companyId: "c1", thresholds: { amber_minutes: 5, red_minutes: 15 } });
    await pausesApi.quietRuns("c1");
    expect(invoke).toHaveBeenLastCalledWith("company_quiet_runs", { companyId: "c1" });
  });
});


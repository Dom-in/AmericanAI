import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { AppError, isNotConnected, toAppError } from "./api";
import { budgetApi } from "./api-budget";
import { checkupApi } from "./api-checkup";
import { grantsApi } from "./api-grants";
import { notifyApi } from "./api-notify";
import { undoApi } from "./api-undo";

describe("safety commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take", async () => {
    const scope = { company: "c1", employee: null };
    await budgetApi.caps("c1");
    expect(invoke).toHaveBeenLastCalledWith("budget_caps", { companyId: "c1" });
    await budgetApi.status("c1", "e1");
    expect(invoke).toHaveBeenLastCalledWith("budget_status", { companyId: "c1", employeeId: "e1" });
    await budgetApi.setCap(scope, "daily", { metric: "tokens", tokens: 5 });
    expect(invoke).toHaveBeenLastCalledWith("budget_set_cap", { scope, period: "daily", limit: { metric: "tokens", tokens: 5 } });
    await budgetApi.removeCap(scope, "monthly", "money");
    expect(invoke).toHaveBeenLastCalledWith("budget_remove_cap", { scope, period: "monthly", metric: "money" });
    await budgetApi.setAllowUnpriced("c1", true);
    expect(invoke).toHaveBeenLastCalledWith("budget_set_allow_unpriced", { companyId: "c1", allow: true });
    await budgetApi.incidents(null, true);
    expect(invoke).toHaveBeenLastCalledWith("budget_incidents", { companyId: null, openOnly: true });
    await budgetApi.resolveIncident("i1", { choice: "dismiss" }, null);
    expect(invoke).toHaveBeenLastCalledWith("budget_resolve_incident", { incidentId: "i1", choice: { choice: "dismiss" }, note: null });

    await undoApi.recentRuns(50);
    expect(invoke).toHaveBeenLastCalledWith("undo_recent_runs", { limit: 50 });
    await undoApi.changes("r1");
    expect(invoke).toHaveBeenLastCalledWith("undo_changes", { runId: "r1" });
    const seen = [{ path: "C:/w/a.txt", after: { state: "present" as const, hash: "h" } }];
    await undoApi.restoreRun("r1", seen, false);
    expect(invoke).toHaveBeenLastCalledWith("undo_restore_run", { runId: "r1", seen, force: false });
    await undoApi.restoreFile("r1", "C:/w/a.txt", true);
    expect(invoke).toHaveBeenLastCalledWith("undo_restore_file", { runId: "r1", path: "C:/w/a.txt", force: true });
    await undoApi.setKept("r1", true);
    expect(invoke).toHaveBeenLastCalledWith("undo_set_kept", { runId: "r1", kept: true });

    await grantsApi.list("c1", null, false);
    expect(invoke).toHaveBeenLastCalledWith("grants_list", { companyId: "c1", employeeId: null, includeInactive: false });
    await grantsApi.revoke("g1", "done");
    expect(invoke).toHaveBeenLastCalledWith("grant_revoke", { grantId: "g1", reason: "done" });
    await grantsApi.setForbidStanding("c1", true, "policy");
    expect(invoke).toHaveBeenLastCalledWith("grant_set_forbid_standing", { companyId: "c1", forbid: true, reason: "policy" });
    await grantsApi.hardRefused();
    expect(invoke).toHaveBeenLastCalledWith("grants_hard_refused", undefined);
    await grantsApi.options("a1");
    expect(invoke).toHaveBeenLastCalledWith("grant_options", { approvalId: "a1" });
    await grantsApi.allowForRun("a1", null);
    expect(invoke).toHaveBeenLastCalledWith("grant_allow_for_run", { approvalId: "a1", note: null });
    await grantsApi.createStanding("a1", 30, "ok");
    expect(invoke).toHaveBeenLastCalledWith("grant_create_standing", { approvalId: "a1", days: 30, note: "ok" });

    await checkupApi.run();
    expect(invoke).toHaveBeenLastCalledWith("checkup_run", { config: null });
    await notifyApi.get();
    expect(invoke).toHaveBeenLastCalledWith("notify_prefs_get", undefined);
  });

  it("recognises not_connected and nothing else as not available", async () => {
    invoke.mockRejectedValueOnce({ code: "not_connected", message: "Desktop notifications is not connected yet.", provider_kind: null, retry_after_secs: null });
    const error = await notifyApi.get().catch((e: unknown) => e);
    expect(error).toBeInstanceOf(AppError);
    expect(isNotConnected(error)).toBe(true);
    expect(isNotConnected(toAppError({ code: "internal", message: "x" }))).toBe(false);
    expect(isNotConnected(new Error("x"))).toBe(false);
  });
});

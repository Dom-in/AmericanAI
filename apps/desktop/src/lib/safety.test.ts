import { describe, expect, it } from "vitest";
import type { Grant } from "./api-grants";
import type { CheckupReport, Finding } from "./api-checkup";
import { DIGEST_INTERVALS, FOCUS_MODES, REMIND_HOURS, type NotifyPrefs } from "./api-notify";
import type { FileChange, RestoreRecord } from "./api-undo";
import { allClear, countBySeverity, fixRoute, sortFindings } from "./checkup";
import { grantState, reasonOk, sortGrants } from "./grants";
import { DEFAULT_REMIND_HOURS, defaultKind, inputToTime, kindPrefs, quietHoursValid, timeToInput, withKindToast } from "./notify";
import { canRestore, restoreSummaryText, summarizeRestore } from "./undo";

describe("undo", () => {
  const change = (kind: FileChange["kind"], restored: string | null = null) => ({ kind, file: { restored_at: restored } }) as FileChange;
  it("restores only changed files not yet restored", () => {
    expect(canRestore(change("modified"))).toBe(true);
    expect(canRestore(change("unchanged"))).toBe(false);
    expect(canRestore(change("created", "2026-12-18T00:00:00Z"))).toBe(false);
  });
  it("summarises what a restore did", () => {
    const rec = (outcome: RestoreRecord["outcome"]) => ({ outcome }) as RestoreRecord;
    const s = summarizeRestore([rec("restored"), rec("restored"), rec("conflict")]);
    expect(s.tone).toBe("warn");
    expect(s.conflicts).toHaveLength(1);
    expect(restoreSummaryText(s)).toBe("2 restored, 1 left alone (changed since the run)");
    expect(summarizeRestore([rec("failed")]).tone).toBe("danger");
    expect(restoreSummaryText(summarizeRestore([]))).toBe("Nothing was restored");
  });
});

describe("grants", () => {
  const now = new Date("2026-12-18T12:00:00Z");
  const g = (over: Partial<Grant>) => ({ id: "g", created_at: "2026-12-01T00:00:00Z", expires_at: "2027-01-01T00:00:00Z", revoked_at: null, ...over }) as Grant;
  it("tells active, revoked and expired apart", () => {
    expect(grantState(g({}), now)).toBe("active");
    expect(grantState(g({ revoked_at: "2026-12-10T00:00:00Z" }), now)).toBe("revoked");
    expect(grantState(g({ expires_at: "2026-12-17T00:00:00Z" }), now)).toBe("expired");
  });
  it("lists active grants first, soonest to expire first", () => {
    const list = [g({ id: "old", expires_at: "2026-12-01T00:00:00Z" }), g({ id: "late", expires_at: "2027-02-01T00:00:00Z" }), g({ id: "soon", expires_at: "2026-12-20T00:00:00Z" })];
    expect(sortGrants(list, now).map((x) => x.id)).toEqual(["soon", "late", "old"]);
  });
  it("needs a reason", () => {
    expect(reasonOk("  ")).toBe(false);
    expect(reasonOk("no longer needed")).toBe(true);
  });
});

describe("notification preferences", () => {
  const prefs: NotifyPrefs = { enabled: true, kinds: {}, quiet_hours: null, critical_bypasses_quiet_hours: false, approvals_bypass_quiet_hours: false, suppress_when_focused: true, focus: "off", digest_every_mins: 30, remind_after_hours: 4, sound: true };
  it("uses the backend defaults for kinds not stored", () => {
    expect(defaultKind("tool_approval").toast).toBe(true);
    expect(defaultKind("task_completed").toast).toBe(false);
    expect(kindPrefs(prefs, "emergency_stop")).toEqual({ toast: true, max_per_hour: 6, coalesce_secs: 120 });
  });
  it("changes one kind and keeps its limits", () => {
    const next = withKindToast(prefs, "review", false);
    expect(next.kinds.review).toEqual({ toast: false, max_per_hour: 6, coalesce_secs: 120 });
    expect(prefs.kinds.review).toBeUndefined();
  });
  it("offers only what the backend accepts for focus mode and reminders", () => {
    // aai-notify FocusMode, DIGEST_INTERVALS and MAX_REMIND_HOURS (72).
    expect([...FOCUS_MODES]).toEqual(["off", "decisions_only", "digest"]);
    expect([...DIGEST_INTERVALS]).toEqual([15, 30, 60]);
    expect(REMIND_HOURS.every((h) => h >= 1 && h <= 72)).toBe(true);
    expect(REMIND_HOURS).toContain(DEFAULT_REMIND_HOURS);
    expect(DIGEST_INTERVALS).toContain(prefs.digest_every_mins as 15 | 30 | 60);
  });
  it("converts times and refuses equal quiet-hour ends", () => {
    expect(timeToInput("22:00:00")).toBe("22:00");
    expect(inputToTime("07:30")).toBe("07:30:00");
    expect(inputToTime("25:00")).toBeNull();
    expect(quietHoursValid({ start: "22:00:00", end: "22:00:00" })).toBe(false);
    expect(quietHoursValid({ start: "22:00:00", end: "07:00:00" })).toBe(true);
    expect(quietHoursValid(null)).toBe(true);
  });
});

describe("health check", () => {
  const f = (id: string, severity: Finding["severity"], fix: Finding["fix"] = null) => ({ id, severity, kind: "problem", title: id, explanation: "", subject: null, details: [], fix }) as Finding;
  it("sorts by severity then id and counts", () => {
    const list = [f("B", "info"), f("A", "high"), f("C", "warn"), f("A2", "high")];
    expect(sortFindings(list).map((x) => x.id)).toEqual(["A", "A2", "C", "B"]);
    expect(countBySeverity(list)).toEqual({ high: 2, warn: 1, info: 1 });
  });
  it("is all clear only when every check ran and found nothing", () => {
    const report: CheckupReport = { generated_at: "", findings: [], checks: [{ group: "AAI-BAK", area: "backups", status: { status: "ran", findings: 0 } }] };
    expect(allClear(report)).toBe(true);
    expect(allClear({ ...report, checks: [{ group: "AAI-BAK", area: "backups", status: { status: "could_not_check", reason: "x" } }] })).toBe(false);
  });
  it("only follows in-app routes", () => {
    expect(fixRoute(f("A", "high", { label: "Open", action: "open_screen", route: "/backups" }))).toBe("/backups");
    expect(fixRoute(f("A", "high", { label: "Open", action: "open_screen", route: "//evil.example" }))).toBeNull();
    expect(fixRoute(f("A", "high", { label: "Back up", action: "back_up_now" }))).toBeNull();
  });
});

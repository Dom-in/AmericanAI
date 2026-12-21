import { describe, expect, it } from "vitest";
import { APPROVAL_KINDS, NOTIFY_KIND_GROUPS, type NotifyPrefs } from "./api-notify";
import { NOTIFY_CHOICES, NOTIFY_CHOICE_ORDER, choiceState, inQuietHours, kindPrefs, minutesOf, withChoice, withKindToast } from "./notify";

const prefs: NotifyPrefs = {
  enabled: true,
  kinds: {},
  quiet_hours: null,
  critical_bypasses_quiet_hours: false,
  approvals_bypass_quiet_hours: false,
  suppress_when_focused: true,
  focus: "off",
  digest_every_mins: 30,
  remind_after_hours: 4,
  sound: true,
};

/** A local wall-clock time on some day; only hours and minutes matter. */
const at = (h: number, m = 0) => new Date(2026, 2, 10, h, m);

describe("notification choices", () => {
  it("covers each kind at most once, and only kinds the backend knows", () => {
    const known = new Set<string>(Object.values(NOTIFY_KIND_GROUPS).flat());
    const all = NOTIFY_CHOICE_ORDER.flatMap((c) => [...NOTIFY_CHOICES[c]]);
    expect(new Set(all).size).toBe(all.length);
    expect(all.every((k) => known.has(k))).toBe(true);
    expect([...NOTIFY_CHOICES.approval]).toEqual([...APPROVAL_KINDS]);
  });

  it("starts from today's defaults: decisions, failures and spending on, finished work off", () => {
    expect(choiceState(prefs, "approval")).toBe("on");
    expect(choiceState(prefs, "question")).toBe("on");
    expect(choiceState(prefs, "failed")).toBe("on");
    expect(choiceState(prefs, "spending")).toBe("on");
    expect(choiceState(prefs, "finished")).toBe("off");
  });

  it("turns every kind of a choice on or off and leaves the others alone", () => {
    const off = withChoice(prefs, "failed", false);
    for (const k of NOTIFY_CHOICES.failed) expect(kindPrefs(off, k).toast).toBe(false);
    expect(choiceState(off, "failed")).toBe("off");
    expect(choiceState(off, "approval")).toBe("on");
    expect(off.kinds.question).toBeUndefined();
    expect(prefs.kinds).toEqual({});
    const on = withChoice(prefs, "finished", true);
    expect(choiceState(on, "finished")).toBe("on");
    expect(kindPrefs(on, "task_completed")).toEqual({ toast: true, max_per_hour: 6, coalesce_secs: 120 });
  });

  it("reports a choice with some kinds off as mixed", () => {
    const mixed = withKindToast(prefs, "plan_decision", false);
    expect(choiceState(mixed, "approval")).toBe("mixed");
    expect(choiceState(withChoice(mixed, "approval", true), "approval")).toBe("on");
  });
});

describe("quiet hours on the local clock", () => {
  it("reads times", () => {
    expect(minutesOf("22:30:00")).toBe(1350);
    expect(minutesOf("07:05")).toBe(425);
    expect(minutesOf("24:00")).toBeNull();
    expect(minutesOf("7:00")).toBeNull();
  });

  it("handles a window that crosses midnight", () => {
    const night = { start: "22:00:00", end: "07:00:00" };
    expect(inQuietHours(night, at(22))).toBe(true);
    expect(inQuietHours(night, at(23, 59))).toBe(true);
    expect(inQuietHours(night, at(0))).toBe(true);
    expect(inQuietHours(night, at(6, 59))).toBe(true);
    expect(inQuietHours(night, at(7))).toBe(false);
    expect(inQuietHours(night, at(12))).toBe(false);
    expect(inQuietHours(night, at(21, 59))).toBe(false);
  });

  it("handles a window within one day", () => {
    const lunch = { start: "12:00:00", end: "13:00:00" };
    expect(inQuietHours(lunch, at(12))).toBe(true);
    expect(inQuietHours(lunch, at(12, 59))).toBe(true);
    expect(inQuietHours(lunch, at(13))).toBe(false);
    expect(inQuietHours(lunch, at(23))).toBe(false);
  });

  it("is never quiet without a valid window", () => {
    expect(inQuietHours(null, at(23))).toBe(false);
    expect(inQuietHours({ start: "08:00:00", end: "08:00:00" }, at(8))).toBe(false);
  });
});

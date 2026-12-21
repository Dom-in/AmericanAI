import { describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { NO_AUDIT_FILTERS, actionLabel, actorLabel, auditQuery, describeAnchor, hiddenFilterCount } from "./audit";

describe("audit log viewer", () => {
  it("reads action codes in words", () => {
    expect(actionLabel("approval.approve_high")).toBe("Approval: approve high risk");
    expect(actionLabel("work.task.review")).toBe("Work: task review");
    expect(actionLabel("sign_in")).toBe("Sign in");
  });

  it("has the codes in the chosen language, and keeps a code it does not know readable", async () => {
    await setLocale("pl");
    expect(actionLabel("employee.hire")).toBe("Pracownik: zatrudnienie");
    expect(actionLabel("budget.cap.set")).toBe("Wydatki: ustawienie limitu");
    expect(actionLabel("event.settings_changed")).toBe("Zmieniono ustawienia");
    expect(actionLabel("brand_new.thing_done")).toBe("Brand new: thing done");
    await setLocale("en");
  });

  it("counts the filters that are folded away, not the outcome", () => {
    expect(hiddenFilterCount({ ...NO_AUDIT_FILTERS, outcome: "denied" })).toBe(0);
    expect(hiddenFilterCount({ ...NO_AUDIT_FILTERS, actorKind: "employee", actorId: "e1", action: "  " })).toBe(2);
  });

  it("sends only the filters that are set, plus the page cursor", () => {
    expect(auditQuery(NO_AUDIT_FILTERS, null)).toEqual({ limit: 50 });
    expect(auditQuery({ ...NO_AUDIT_FILTERS, actorKind: "employee", action: " task. ", companyId: "c1", outcome: "denied" }, 120, 10)).toEqual({
      limit: 10,
      actor_kind: "employee",
      action: "task.",
      company_id: "c1",
      outcome: "denied",
      before_seq: 120,
    });
  });

  it("names actors it knows and shows the id of those it does not", () => {
    const names = (id: string) => (id === "e1" ? "Ada" : undefined);
    expect(actorLabel({ kind: "employee", id: "e1", session_id: null }, names)).toBe("Ada");
    expect(actorLabel({ kind: "employee", id: "0000-abcdef12", session_id: null }, names)).toBe("AI employee abcdef12");
    expect(actorLabel({ kind: "system", id: null, session_id: null }, names)).toBe("System");
    expect(actorLabel({ kind: "human", id: "u-1", session_id: "s" }, names)).toBe("Person u-1");
  });

  it("describes the anchor in words", () => {
    expect(describeAnchor("current")).toBe("Anchored");
    expect(describeAnchor({ behind: 2 })).toBe("2 newest entries are not yet anchored");
    expect(describeAnchor("missing")).toBe("Anchor missing");
  });
});

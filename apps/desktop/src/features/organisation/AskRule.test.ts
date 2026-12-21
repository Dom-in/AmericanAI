import { describe, expect, it } from "vitest";
import { backendLine } from "@/lib/backendText";
import { t } from "@/lib/i18n";
import { askChoices } from "./AskRule";

describe("when an employee asks: what the owner can choose", () => {
  it("offers the company's rule and only stricter ones", () => {
    const values = (p: Parameters<typeof askChoices>[0]) => askChoices(p).map((c) => c.value);
    expect(values("allow_within_limits")).toEqual(["allow_within_limits", "ask_for_high_risk", "always_ask"]);
    expect(values("ask_for_high_risk")).toEqual(["allow_within_limits", "always_ask"]);
    expect(values("always_ask")).toEqual(["allow_within_limits"]);
    expect(askChoices("ask_for_high_risk")[0]?.label).toContain(t("companies.policy.ask_for_high_risk"));
  });
});

describe("the notices about restored rules", () => {
  // Written by crates/aai-app/src/jobs/kept_rules.rs.
  it("are recognised with the names in them", () => {
    expect(backendLine("Employees ask you first, as their job says")).toBe(t("backend.jobRules.restoredTitle"));
    expect(backendLine("An earlier version did not keep to it. Now they do: Ola, Jan")).toBe(t("backend.jobRules.restoredBody", { names: "Ola, Jan" }));
    expect(backendLine("Decide when these employees ask you")).toBe(t("backend.jobRules.unclearTitle"));
    expect(backendLine("The job they were hired for is gone, so its rule is not known. Until you decide, they ask before every change: Ola")).toBe(t("backend.jobRules.unclearBody", { names: "Ola" }));
  });
});

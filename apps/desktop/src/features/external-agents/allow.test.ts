import { beforeEach, describe, expect, it, vi } from "vitest";
import { AGENT_APPS, extensionsApi, type ExtensionGrant } from "@/lib/api-extensions";
import { allowAgentApps } from "./allow";

const allows = (company_allows: boolean) => [{ tool: AGENT_APPS, kind: "agent_apps", label: "", known: true, company_allows, employee_has: null }] as ExtensionGrant[];
const set = vi.spyOn(extensionsApi, "setGrant");
const there = vi.spyOn(extensionsApi, "grants");
const calls = () => set.mock.calls.map(([, who, , on]) => [who, on]);

beforeEach(() => {
  set.mockReset().mockResolvedValue(null);
  there.mockReset().mockResolvedValue(allows(false));
});

describe("allowing one employee to work through the agent apps", () => {
  it("allows the company first, and only when it does not yet", async () => {
    await allowAgentApps("c", "e");
    expect(calls()).toEqual([[null, true], ["e", true]]);
    set.mockClear();
    there.mockResolvedValue(allows(true));
    await allowAgentApps("c", "e");
    expect(calls()).toEqual([["e", true]]);
  });

  it("takes the company's rule back when the employee is refused", async () => {
    set.mockImplementation(async (_c, who) => (who === "e" ? Promise.reject(new Error("refused")) : null));
    await expect(allowAgentApps("c", "e")).rejects.toThrow("refused");
    expect(calls()).toEqual([[null, true], ["e", true], [null, false]]);
  });

  it("leaves a rule alone that was there before", async () => {
    there.mockResolvedValue(allows(true));
    set.mockRejectedValue(new Error("refused"));
    await expect(allowAgentApps("c", "e")).rejects.toThrow("refused");
    expect(calls()).toEqual([["e", true]]);
  });

  it("says that the company's rules stay changed when they cannot be put back", async () => {
    set.mockImplementation(async (_c, who, _t, on) => (who === null && on ? null : Promise.reject(new Error(who ? "refused" : "locked"))));
    await expect(allowAgentApps("c", "e")).rejects.toThrow(/refused.*rules were already changed.*locked/);
  });
});

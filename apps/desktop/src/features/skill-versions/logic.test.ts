import { describe, expect, it } from "vitest";
import type { ApprovedVersion } from "@/lib/api-skill-versions";
import type { SkillPermissions } from "@/lib/api-extensions";
import { restoreChanges } from "./logic";

const none: SkillPermissions = { tools: [], network_hosts: [], filesystem: [], scripts: false };
const version = (over: Partial<ApprovedVersion>): ApprovedVersion => ({
  version: "1.0.0",
  installed: false,
  restorable: true,
  approved_at: "2026-12-01T10:00:00Z",
  approved_by: "Owner",
  content_hash: "abc",
  granted: none,
  regained: none,
  lost: none,
  skills: ["review"],
  ...over,
});

describe("restoreChanges", () => {
  it("names every permission that comes back or goes away", () => {
    const c = restoreChanges(version({ regained: { ...none, network_hosts: ["api.example.com"], scripts: true }, lost: { ...none, tools: ["shell.run"] } }), version({ installed: true }));
    expect(c.regained).toEqual(["Reach api.example.com over the network", "Have its scripts run"]);
    expect(c.lost).toEqual(["Use the tool shell.run"]);
    expect(c.skillsBack).toEqual([]);
    expect(c.skillsGone).toEqual([]);
  });

  it("names skills only one of the two versions has", () => {
    const c = restoreChanges(version({ skills: ["review", "legacy"] }), version({ installed: true, skills: ["review", "audit"] }));
    expect(c.skillsBack).toEqual(["legacy"]);
    expect(c.skillsGone).toEqual(["audit"]);
  });

  it("works when no version is installed", () => {
    expect(restoreChanges(version({}), undefined).skillsBack).toEqual(["review"]);
  });
});

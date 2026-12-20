import { describe, expect, it } from "vitest";
import { acpAgentId, acpAgentSpec, mayManageAgents, programOk, splitArguments } from "./acp-spec";

const notes = { terms: "terms", noKey: "no key", sandbox: "sandbox" };

describe("start arguments", () => {
  it("splits on spaces and keeps quoted text together", () => {
    expect(splitArguments("")).toEqual([]);
    expect(splitArguments("  serve   --stdio ")).toEqual(["serve", "--stdio"]);
    expect(splitArguments('--root "C:\\My Files" ""')).toEqual(["--root", "C:\\My Files", ""]);
  });
  it("refuses a quote that is never closed", () => {
    expect(splitArguments('--root "C:\\My')).toBeNull();
  });
});

describe("program", () => {
  it("takes a bare name or a full path, never a relative path", () => {
    for (const p of ["my-agent", "C:\\Tools\\agent.exe", "/usr/bin/agent"]) expect(programOk(p), p).toBe(true);
    for (const p of ["", "  ", "bin/agent", "..\\agent.exe", "C:agent.exe"]) expect(programOk(p), p).toBe(false);
  });
});

describe("id", () => {
  it("never reuses an id that is taken", () => {
    expect(acpAgentId("My Agent!", [])).toBe("acp-my-agent");
    expect(acpAgentId("My Agent", ["acp-my-agent", "acp-my-agent-2"])).toBe("acp-my-agent-3");
  });
  it("is valid for names without Latin letters and for long names", () => {
    expect(acpAgentId("Агент", [])).toBe("acp-agent");
    expect(acpAgentId("a".repeat(200), [])).toMatch(/^[a-z0-9-]{1,64}$/);
  });
});

describe("saved settings", () => {
  it("speaks the protocol both ways, one run at a time, with no key and nothing passed through", () => {
    const spec = acpAgentSpec({ name: " My Agent ", program: " my-agent ", startArguments: "acp" }, [], notes);
    expect(spec).toMatchObject({
      id: "acp-my-agent",
      display_name: "My Agent",
      executable: "my-agent",
      args: ["acp"],
      prompt_delivery: "protocol",
      output_format: "agent_client_protocol",
      env_passthrough: [],
      max_concurrent_runs: 1,
      api_key_exposure_acknowledged: false,
    });
    expect(spec.auth.api_key).toEqual({ status: "not_allowed", reason: "no key" });
    expect(spec.auth.terms_source).toBe("terms");
  });
});

describe("who may manage agents", () => {
  it("is the owner or an admin, never anyone else or nobody", () => {
    expect(mayManageAgents("owner")).toBe(true);
    expect(mayManageAgents("admin")).toBe(true);
    for (const r of ["manager", "member", "viewer", null, undefined] as const) expect(mayManageAgents(r), String(r)).toBe(false);
  });
});

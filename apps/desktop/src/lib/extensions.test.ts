import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "./i18n";
import type { McpServerView } from "./api-extensions";
import { SEVERITY, TOOL_APPROVAL, TRUST, formatBytes, grantFrom, nextStep, permissionItems, scopeLabel, skillsRefusedFor, splitArgs, toolCovered } from "./extensions";

function view(over: Partial<McpServerView> = {}): McpServerView {
  return {
    server: { id: "s", name: "Issues", slug: "issues", transport: { type: "http" }, enabled: true, trust: "untrusted", this_pc_only: false, created_at: "", last_connected_at: null, last_error: null, last_error_at: null },
    target: "https://example.test/mcp",
    launch: { required: false, approved: true, spec_hash: null, command: null, working_dir: null, env_names: [], approved_by: null, approved_at: null },
    workforce: { tool_list_hash: "h", approval: null, state: "not_approved", blockers: [], tools: [], launch_approved: true, remote: true },
    tools: [],
    registered_at_start: [],
    restart_needed: false,
    permission: "mcp.issues",
    sign_in: null,
    can_sign_in: true,
    ...over,
  };
}

const tool = { name: "list", exposed_name: "mcp.issues.list", title: null, description: "", hints: { read_only: null, destructive: null, idempotent: null, open_world: null }, policy: { enabled: true, risk: "high" as const, side_effect: "unknown", requires_approval: false }, approval: "approved" as const, definition_hash: "d", approved_description: null, present: true };

describe("MCP server steps", () => {
  it("walks the owner through every step in order", () => {
    expect(nextStep(view())).toBe("Connect to read its tools.");
    expect(nextStep(view({ launch: { ...view().launch, required: true, approved: false } }))).toBe("Approve its launch command.");
    expect(nextStep(view({ tools: [{ ...tool, policy: { ...tool.policy, enabled: false } }] }))).toContain("Review and enable");
    expect(nextStep(view({ tools: [tool] }))).toContain("trust");
    const trusted = view({ tools: [tool], server: { ...view().server, trust: "standard" } });
    expect(nextStep(trusted)).toContain("Approve its tool list");
    expect(nextStep({ ...trusted, workforce: { ...trusted.workforce, state: "approved" }, restart_needed: true })).toContain("Restart");
    expect(nextStep({ ...trusted, workforce: { ...trusted.workforce, state: "approved" } })).toBeNull();
  });

  it("names skill scopes", () => {
    expect(scopeLabel({ kind: "global" })).toBe("Everyone");
    expect(scopeLabel({ kind: "company", id: "c" }, new Map([["c", "Studio"]]))).toBe("Company: Studio");
  });
});

describe("command lines", () => {
  it("keeps quoted parts together", () => {
    expect(splitArgs('npx -y "my server" --port 3')).toEqual(["npx", "-y", "my server", "--port", "3"]);
    expect(splitArgs("   ")).toEqual([]);
  });
});

describe("skill permissions", () => {
  const requested = { tools: ["Read", "Bash(git:*)"], network_hosts: ["api.example.com"], filesystem: [{ path: "workspace", access: "write" as const }], scripts: true };

  it("lists every requested item and grants only what was chosen", () => {
    const items = permissionItems(requested);
    expect(items.map((i) => i.key)).toEqual(["tool:Read", "tool:Bash(git:*)", "host:api.example.com", "fs:write:workspace", "scripts"]);
    expect(grantFrom(requested, new Set())).toEqual({ tools: [], network_hosts: [], filesystem: [], scripts: false });
    expect(grantFrom(requested, new Set(["tool:Read", "scripts", "tool:Delete"]))).toEqual({ tools: ["Read"], network_hosts: [], filesystem: [], scripts: true });
    expect(grantFrom({ ...requested, scripts: false }, new Set(["scripts"])).scripts).toBe(false);
  });

  it("knows which skills would be refused for want of a tool", () => {
    expect(toolCovered("Bash(git:*)", ["Bash"])).toBe(true);
    expect(toolCovered("Bash", ["Bash(git:*)"])).toBe(false);
    const skill = (name: string, allowed_tools: string[]) => ({ skill: { package_id: "p", name }, version: "1", description: "", allowed_tools, body_tokens: 0 });
    expect(skillsRefusedFor([skill("a", []), skill("b", ["Read"]), skill("c", ["Bash(git:*)"])], ["Bash"])).toEqual(["b"]);
  });

  it("formats sizes", () => {
    expect(formatBytes(12)).toBe("12 B");
    expect(formatBytes(2048)).toBe("2.0 KB");
  });
});

describe("labels follow the app language", () => {
  afterEach(() => setLocale("en"));
  it("translates trust, approval, severity, scopes and permissions", async () => {
    expect(TRUST.untrusted.label).toBe("Untrusted");
    await setLocale("pl");
    expect(TRUST.untrusted.label).toBe("Niezaufany");
    expect(TOOL_APPROVAL.approved.label).toBe("Zatwierdzone");
    expect(SEVERITY.critical.label).toBe("Krytyczna");
    expect(scopeLabel({ kind: "company", id: "c" }, new Map([["c", "Acme"]]))).toBe("Firma: Acme");
    expect(permissionItems({ tools: [], network_hosts: ["api.example.test"], filesystem: [], scripts: false })[0]?.label).toBe("Łączenie się przez sieć z: api.example.test");
    await setLocale("de");
    expect(TRUST.trusted.help).toMatch(/Modelle/);
    expect(nextStep(view({ server: { ...view().server, enabled: false } }))).toBe("Schalten Sie den Server ein.");
  });
});

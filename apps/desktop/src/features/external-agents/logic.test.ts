import { describe, expect, it } from "vitest";
import type { ExtAgentView } from "@/lib/api-ext-agents";
import { canSignIn, connectionText } from "./logic";

const agent = (over: Partial<ExtAgentView> = {}): ExtAgentView => ({
  spec: {
    id: "claude-code",
    display_name: "Claude Code",
    executable: "claude",
    args: [],
    auth: { mode: "vendor_login", vendor_login: { status: "allowed" }, api_key: { status: "allowed" }, terms_source: "docs", login: { args: ["/login"], instructions: "Sign in" } },
    run_style: "headless",
    sandbox_notes: "",
  },
  saved: true,
  enabled: true,
  access: "account",
  detection: { agent_id: "claude-code", installed: true, path: "C:\\bin\\claude.exe", version: "2.1.0", problem: null },
  connection: { state: "signed_in" },
  quota: null,
  quota_note: "not reported",
  warnings: [],
  ...over,
});

describe("external agents", () => {
  it("states the vendor's refusal and missing CLIs with the backend's reason", () => {
    const refused = connectionText({ state: "not_allowed_by_vendor_terms", mode: "vendor_login", reason: "terms forbid it" });
    expect(refused.tone).toBe("danger");
    expect(refused.detail).toBe("terms forbid it");
    const missing = connectionText({ state: "cli_missing", looked_for: "claude.exe on PATH" });
    expect(missing.detail).toContain("claude.exe on PATH");
    expect(connectionText({ state: "signed_in" }).tone).toBe("ok");
  });

  it("offers sign-in only through an allowed, installed vendor login", () => {
    expect(canSignIn(agent())).toBe(true);
    expect(canSignIn(agent({ detection: { agent_id: "x", installed: false, path: null, version: null, problem: "missing" } }))).toBe(false);
    const a = agent();
    expect(canSignIn({ ...a, spec: { ...a.spec, auth: { ...a.spec.auth, vendor_login: { status: "not_allowed", reason: "no" } } } })).toBe(false);
    expect(canSignIn({ ...a, spec: { ...a.spec, auth: { ...a.spec.auth, mode: "api_key" } } })).toBe(false);
  });
});

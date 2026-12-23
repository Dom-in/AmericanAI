import { describe, expect, it } from "vitest";
import type { ExtAgentView } from "@/lib/api-ext-agents";
import { setLocale } from "@/lib/i18n";
import { appName, canSignIn, connectionText, needsKeyAcknowledgement, ownersAppText, specToAdd, staffingOptions } from "./logic";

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
  owners_sign_in: true,
  file_work: "limited",
  one_account: false,
  detection: { agent_id: "claude-code", installed: true, path: "C:\\bin\\claude.exe", version: "2.1.0", problem: null },
  connection: { state: "signed_in" },
  usage: null,
  quota_note: "not reported",
  warnings: [],
  ...over,
});

describe("external agents", () => {
  it("says when an employee works on the owner's own account and plan", () => {
    const own = agent();
    const key = agent({ spec: { ...own.spec, id: "claude-code-key" }, access: "api_key", owners_sign_in: false });
    expect(ownersAppText([own, key], "claude-code", "Ada")).toBe(
      "Ada works through Claude Code, on the owner's own account and plan. Everyone who can give Ada work or write to Ada in the chat uses that plan.",
    );
    expect(ownersAppText([own, key], "claude-code-key", "Ada")).toBeNull();
    expect(ownersAppText([own], null, "Ada")).toBeNull();
    expect(ownersAppText(undefined, "claude-code", "Ada")).toBeNull();
  });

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
    expect(canSignIn({ ...a, spec: { ...a.spec, id: "claude-code-account-1", account_of: "claude-code" } })).toBe(false);
  });
});

describe("staffingOptions", () => {
  it("offers only added, enabled agents and keeps a current choice that is no longer enabled", () => {
    const on = agent();
    const off = agent({ enabled: false, spec: { ...agent().spec, id: "codex", display_name: "Codex" } });
    const preset = agent({ saved: false, spec: { ...agent().spec, id: "gemini", display_name: "Gemini CLI" } });
    expect(staffingOptions([on, off, preset], "")).toEqual([{ id: "claude-code", label: "Claude Code" }]);
    const kept = staffingOptions([on, off, preset], "codex");
    expect(kept.map((o) => o.id)).toEqual(["claude-code", "codex"]);
    expect(kept[1]?.label).toContain("Codex");
  });
});

describe("appName", () => {
  it("says how the built-in apps are paid for in the owner's language, and leaves other names alone", async () => {
    await setLocale("pl");
    try {
      expect(appName("Claude Code (your subscription)")).toBe("Claude Code (twoja subskrypcja)");
      expect(appName("Gemini CLI (API key)")).toBe("Gemini CLI (klucz API)");
      expect(appName("Moja aplikacja (test)")).toBe("Moja aplikacja (test)");
    } finally {
      await setLocale("en");
    }
  });
});

describe("built-in app names", () => {
  it("names every built-in app by its key in the owner's language, with the backend's name as the fallback", async () => {
    await setLocale("pl");
    try {
      expect(appName("Antigravity (your Google account)", "antigravity")).toBe("Antigravity (twoje konto Google)");
      expect(appName("GitHub Copilot CLI (your Copilot account, not API)", "copilot-cli")).toBe("GitHub Copilot CLI (twoje konto Copilot, nie API)");
      expect(appName("Freebuff (open in terminal)", "freebuff")).toBe("Freebuff (otwierany w terminalu)");
      expect(appName("Claude Code (your subscription)", "claude-code")).toBe("Claude Code (twoja subskrypcja)");
      expect(appName("Mistral Vibe (API key)", "mistral-vibe")).toBe("Mistral Vibe (klucz API)");
      expect(appName("Something new (later)", "a-key-this-build-does-not-know")).toBe("Something new (later)");
      expect(appName("Mój Claude", null)).toBe("Mój Claude");
    } finally {
      await setLocale("en");
    }
  });
});

describe("adding an app in API-key mode", () => {
  const keyed = agent({ saved: false, spec: { ...agent().spec, id: "gemini-cli", auth: { ...agent().spec.auth, mode: "api_key" }, api_key_exposure_acknowledged: false } });

  it("asks the owner first, and sends the acknowledgement only once it was ticked", () => {
    expect(needsKeyAcknowledgement(keyed)).toBe(true);
    expect(specToAdd(keyed, false).api_key_exposure_acknowledged).toBe(false);
    expect(specToAdd(keyed, true).api_key_exposure_acknowledged).toBe(true);
    expect(keyed.spec.api_key_exposure_acknowledged, "the listed spec is not changed").toBe(false);
  });

  it("does not ask for an app on the owner's own sign-in", () => {
    const own = agent({ saved: false });
    expect(needsKeyAcknowledgement(own)).toBe(false);
    expect(specToAdd(own, true)).toBe(own.spec);
  });
});

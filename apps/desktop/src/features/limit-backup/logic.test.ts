import { describe, expect, it } from "vitest";
import type { Backup, BackupView } from "@/lib/api-ext-agents";
import { setLocale } from "@/lib/i18n";
import { addable, backupName, costText, handoverLine, lockedWhy, MAX_BACKUPS, moved, planAgentName, planOf, refused, unusableText, withAdded, without } from "./logic";

const codex: Backup = { kind: "app", agent: "codex" };
const gemini: Backup = { kind: "app", agent: "gemini" };
const local: Backup = { kind: "model", account_id: "a1", model_id: "llama" };
const view = (backup: Backup, over: Partial<BackupView> = {}): BackupView => ({ backup, name: backup.kind === "app" ? backup.agent : backup.model_id, cost: null, unusable: null, resets_at: null, ...over });

describe("the ordered list of backups", () => {
  it("moves one place up or down and never out of the list", () => {
    expect(moved([codex, gemini, local], 2, -1)).toEqual([codex, local, gemini]);
    expect(moved([codex, gemini, local], 0, 1)).toEqual([gemini, codex, local]);
    expect(moved([codex, gemini], 0, -1)).toEqual([codex, gemini]);
    expect(moved([codex, gemini], 1, 1)).toEqual([codex, gemini]);
  });

  it("adds at the end once, up to the most the app allows, and removes by place", () => {
    expect(withAdded([codex], local)).toEqual([codex, local]);
    expect(withAdded([codex], { kind: "app", agent: "codex" })).toEqual([codex]);
    const full = Array.from({ length: MAX_BACKUPS }, (_, i): Backup => ({ kind: "app", agent: `a${i}` }));
    expect(withAdded(full, codex)).toEqual(full);
    expect(without([codex, gemini, local], 1)).toEqual([codex, local]);
  });

  it("saves what the screen shows", () => {
    expect(planOf({ at_limit: "hand_over", backups: [view(codex), view(local)] })).toEqual({ at_limit: "hand_over", backups: [codex, local] });
  });

  it("never offers another account of the same app, nor one chosen already", () => {
    const work = view({ kind: "app", agent: "claude-code-account-1" }, { unusable: "same_vendor" });
    const choices = [view(codex), view(gemini, { unusable: "off" }), work, view(local)];
    expect(addable(choices, [codex]).map((c) => c.backup)).toEqual([gemini, local]);
    expect(refused(choices)).toEqual([work]);
  });

  it("never offers an app whose company is unknown, nor one on the owner's sign-in to an admin", () => {
    const wrapped = view({ kind: "app", agent: "wrapped" }, { unusable: "unknown_vendor" });
    const owners = view({ kind: "app", agent: "copilot-cli" }, { unusable: "owner_only" });
    const choices = [wrapped, owners, view(local)];
    expect(addable(choices, []).map((c) => c.backup)).toEqual([local]);
    expect(refused(choices)).toEqual([wrapped, owners]);
    expect(unusableText(wrapped, "Claude Code")).toContain("another account of Claude Code");
    expect(unusableText(owners, "Claude Code")).toContain("only the owner");
  });
});

describe("what the screen says", () => {
  it("names the cost honestly and the reason a backup is skipped", () => {
    expect(costText("paid_per_message")).toContain("money");
    expect(costText("free")).toContain("this computer");
    expect(costText(null)).toBe("cost not known");
    expect(unusableText(view(codex), "Claude Code")).toBeNull();
    expect(unusableText(view(codex, { unusable: "same_vendor" }), "Claude Code")).toContain("Claude Code");
    expect(unusableText(view(codex, { unusable: "at_limit", resets_at: "2026-12-22T14:00:00Z" }), "Claude Code")).toContain("skipped");
    expect(unusableText(view(codex, { unusable: "at_limit" }), "Claude Code")).toBe("It or another app from the same company is at its limit, so it is skipped for now");
    expect(unusableText(view(codex, { unusable: "two_of_one_vendor" }), "Claude Code")).toContain("same company");
  });

  it("switches the controls off with the reason", () => {
    expect(lockedWhy({ agent: "claude-code", may_change: true })).toBeNull();
    expect(lockedWhy({ agent: "claude-code", may_change: false })).toContain("owner");
    expect(lockedWhy({ agent: null, may_change: true })).toContain("no agent app");
  });

  it("says who works now and until when, or that the time is not known", () => {
    expect(handoverLine({ to_name: "Codex", from_name: "Claude Code", until: "2026-12-22T14:00:00Z" })).toMatch(/^Codex carries on until Claude Code's limit resets at .+\.$/);
    expect(handoverLine({ to_name: "Codex", from_name: "Claude Code", until: null })).toBe("Codex carries on until Claude Code's limit resets. Claude Code did not say when.");
  });
});

describe("backup names", () => {
  it("names a built-in app as everywhere else, and a model by its parts, in the owner's language", async () => {
    await setLocale("pl");
    try {
      const agy: Backup = { kind: "app", agent: "antigravity" };
      expect(backupName(view(agy, { name: "Antigravity", preset: "antigravity" }))).toBe("Antigravity (twoje konto Google)");
      expect(backupName(view(codex, { name: "Codex" }))).toBe("Codex");
      const practice = view(local, { name: "Practice mode (not a real AI) / mock-fast", model: { account: "Practice mode (not a real AI)", provider: "mock", model_id: "mock-fast" } });
      expect(backupName(practice)).toBe("Tryb próbny (nie prawdziwa AI) / mock-fast");
      expect(backupName(view(local, { name: "Home / llama", model: { account: "Home", provider: "ollama", model_id: "llama" } }))).toBe("Home / llama");
      expect(planAgentName({ agent_name: "Claude Code", agent_preset: "claude-code" })).toBe("Claude Code (twoja subskrypcja)");
      expect(planAgentName({ agent_name: "Claude Code: Work", agent_preset: null })).toBe("Claude Code: Work");
    } finally {
      await setLocale("en");
    }
  });
});

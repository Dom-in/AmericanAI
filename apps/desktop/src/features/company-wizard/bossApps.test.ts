import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { WizardBody } from "./CompanyWizard";
import { setLocale } from "@/lib/i18n";
import { bossAppCost, bossAppLabel, bossAppOptions, bossAppReason } from "./bossApps";
import { POOL, REPORT, TEMPLATES, pendingApi } from "./fixtures.test-data";
import { bossCandidates, buildCreateRequest, chooseBoss, chooseBossApp, emptyDraft, stepProblem, summarise, type WizardContext } from "./logic";
import type { BossAppChoice } from "./types";

const CLAUDE: BossAppChoice = { agent_id: "claude-code", app: "Claude Code", label: "Claude Code (your subscription)", plan_of: "Claude", can_be_boss: true, block: null, reason: null };
const WORK: BossAppChoice = { ...CLAUDE, agent_id: "claude-code-work", label: "Claude Code – Work" };
const FREEBUFF: BossAppChoice = {
  agent_id: "freebuff",
  app: "Freebuff",
  label: "Freebuff (open in terminal)",
  plan_of: null,
  can_be_boss: false,
  block: "terminal_only",
  reason: "Freebuff only opens in a terminal you drive, so it cannot plan or answer by itself",
};
const SIGNED_OUT: BossAppChoice = { ...CLAUDE, agent_id: "claude-code-home", label: "Claude Code – Home", can_be_boss: false, block: "not_signed_in", reason: "Claude Code – Home is not signed in" };

const apps = bossAppOptions([FREEBUFF, CLAUDE, SIGNED_OUT, WORK]);
const ctx: WizardContext = { templates: TEMPLATES, candidates: bossCandidates(POOL, REPORT), apps };
const named = { ...emptyDraft(), basics: { name: "Acme", mission: "", template_id: null } };

describe("coding apps in the boss picker", () => {
  it("lists every connected app, the usable ones first and Claude Code first within each, each signed-in account by its name", () => {
    expect(apps.map((a) => a.choice.label)).toEqual(["Claude Code (your subscription)", "Claude Code – Work", "Claude Code – Home", "Freebuff (open in terminal)"]);
    expect(bossAppOptions([{ ...FREEBUFF, can_be_boss: true, block: null }, CLAUDE]).map((a) => a.choice.app)).toEqual(["Claude Code", "Freebuff"]);
    expect(apps.map((a) => a.selectable)).toEqual([true, true, false, false]);
  });

  it("names a built-in app in the owner's language, and an account by the owner's name", async () => {
    await setLocale("pl");
    try {
      expect(bossAppLabel({ ...CLAUDE, preset: "claude-code" })).toBe("Claude Code (twoja subskrypcja)");
      expect(bossAppLabel({ ...FREEBUFF, preset: "freebuff" })).toBe("Freebuff (otwierany w terminalu)");
      expect(bossAppLabel({ label: "Antigravity (your Google account)", preset: "antigravity" })).toBe("Antigravity (twoje konto Google)");
      expect(bossAppLabel(WORK)).toBe("Claude Code – Work");
    } finally {
      await setLocale("en");
    }
  });

  it("says why an app is switched off", () => {
    expect(bossAppReason(FREEBUFF)).toBe("Freebuff only opens in a terminal you drive, so it cannot plan or answer by itself.");
    expect(bossAppReason(SIGNED_OUT)).toBe("Claude Code – Home is not signed in. Sign in under AI accounts.");
    expect(bossAppReason(CLAUDE)).toBeNull();
  });

  it("never calls a subscription free and invents no numbers", () => {
    expect(bossAppCost(CLAUDE)).toBe("Uses your Claude plan's limits");
    expect(bossAppCost(FREEBUFF)).toBe("Uses your own Freebuff account");
    for (const a of apps) expect(a.cost.toLowerCase()).not.toMatch(/free\b|\d/);
  });

  it("a boss in an app has no fallback chain and is created as an app", () => {
    const d = chooseBossApp(named, "claude-code");
    expect(stepProblem("boss", d, ctx)).toBeNull();
    expect(stepProblem("chain", d, ctx)).toBeNull();
    expect(buildCreateRequest(d, ctx)).toMatchObject({ boss: null, boss_app: "claude-code", boss_chain: { steps: [] }, boss_staffing_mode: "off" });
    const rows = summarise(d, ctx);
    expect(rows.find((r) => r.step === "boss")?.value).toBe("Claude Code (your subscription)");
    expect(rows.find((r) => r.step === "boss")?.detail).toContain("Uses your Claude plan's limits");
    expect(rows.find((r) => r.step === "chain")?.detail).toContain("never switches to another AI");
  });

  it("refuses an app that cannot be the boss, with its reason", () => {
    const d = chooseBossApp(named, "freebuff");
    expect(stepProblem("boss", d, ctx)).toContain("only opens in a terminal you drive");
    expect(buildCreateRequest(d, ctx)).toBeNull();
  });

  it("switching between an app and a model keeps only one boss", () => {
    const onApp = chooseBossApp(named, "claude-code");
    const model = ctx.candidates!.find((c) => c.selectable)!.item;
    const back = chooseBoss(onApp, model);
    expect(back.boss_app_id).toBeNull();
    expect(back.boss_item_id).toBe(model.id);
    expect(buildCreateRequest(back, ctx)).toMatchObject({ boss_app: null });
  });

  it("shows the apps in their own group, switched off with the reason", () => {
    const html = renderToStaticMarkup(
      createElement(WizardBody, {
        api: pendingApi,
        templates: { status: "ready", data: TEMPLATES },
        pool: { status: "ready", data: { pool: { items: POOL, checked_at: "x" }, report: REPORT } },
        apps: { status: "ready", data: [FREEBUFF, CLAUDE] },
        onRetryTemplates: () => {},
        onRetryPool: () => {},
        onOpenAgents: () => {},
        initialStep: 1,
        initialDraft: named,
      }),
    );
    expect(html).toContain("Coding apps with your sign-in");
    expect(html).toContain("Claude Code (your subscription)");
    expect(html).toContain("Freebuff only opens in a terminal you drive");
  });
});

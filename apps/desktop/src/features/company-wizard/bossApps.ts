/**
 * The boss on a coding app signed in with the owner's own account (Claude Code), instead of a
 * model in AI accounts: what the boss pickers say about each app. The backend decides which apps
 * can be the boss (crates/aai-app/src/boss_app.rs) and refuses the others whoever asks; this only
 * words it.
 */
import { backendText } from "@/lib/backendText";
import { appName } from "@/features/external-agents/logic";
import { t } from "@/lib/i18n";
import type { BossAppBlock, BossAppChoice } from "./types";

/** A coding app as one option of a boss picker. */
export interface BossAppOption {
  choice: BossAppChoice;
  /** Its name in the owner's language. */
  label: string;
  selectable: boolean;
  /** What it costs, in honest words: a plan's limits, never "free". */
  cost: string;
  /** Why it is switched off; null when it can be chosen. */
  reason: string | null;
}

/** The app's name as the owner reads it: a built-in app in the owner's language. */
export function bossAppLabel(choice: Pick<BossAppChoice, "label" | "preset">): string {
  return appName(choice.label, choice.preset);
}

/** "Uses your Claude plan's limits." A subscription is never called free, and no numbers are made up. */
export function bossAppCost(choice: BossAppChoice): string {
  return choice.plan_of ? t("bossApp.usesPlan", { plan: choice.plan_of }) : t("bossApp.usesYourAccount", { app: choice.app });
}

const BLOCK_KEY: Record<BossAppBlock, string> = {
  terminal_only: "bossApp.block.terminalOnly",
  no_chat: "bossApp.block.noChat",
  turned_off: "bossApp.block.turnedOff",
  not_signed_in: "bossApp.block.notSignedIn",
  not_installed: "bossApp.block.notInstalled",
};

/** Why `choice` cannot be the boss, in the owner's language; null when it can. */
export function bossAppReason(choice: BossAppChoice): string | null {
  if (choice.can_be_boss) return null;
  if (choice.block) return t(BLOCK_KEY[choice.block], { app: choice.app, name: bossAppLabel(choice) });
  return choice.reason ? backendText(choice.reason).text : t("bossApp.block.unknown", { app: choice.app });
}

/** Claude Code leads the app choices: it is the app the boss works in best. */
const FIRST_APP = "claude-code";
const isFirstApp = (c: BossAppChoice) => c.agent_id === FIRST_APP || c.agent_id.startsWith(`${FIRST_APP}-`) || c.app === "Claude Code";

/** Every connected coding app, those that can be the boss first, Claude Code first within each; the others stay listed, switched off. */
export function bossAppOptions(choices: readonly BossAppChoice[]): BossAppOption[] {
  return [...choices]
    .sort((a, b) => Number(b.can_be_boss) - Number(a.can_be_boss) || Number(isFirstApp(b)) - Number(isFirstApp(a)))
    .map((choice) => ({ choice, label: bossAppLabel(choice), selectable: choice.can_be_boss, cost: bossAppCost(choice), reason: bossAppReason(choice) }));
}

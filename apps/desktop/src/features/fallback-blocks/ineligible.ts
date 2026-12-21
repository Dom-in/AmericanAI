/**
 * Why a model may not be used, in the owner's words. aai-staffing writes the
 * reasons in English for its own records (`eligibility.rs`) and joins them
 * with "; "; each is recognised here by its fixed part.
 */
import { formatInt } from "@/lib/format";
import { t } from "@/lib/i18n";
import { TIER_LABEL } from "./logic";
import type { Tier } from "./types";

type Rule = [pattern: RegExp, say: (m: RegExpMatchArray) => string, fixableInModels?: boolean];

const tier = (word: string | undefined) => {
  const key = (word ?? "").toLowerCase();
  return key in TIER_LABEL ? TIER_LABEL[key as Tier] : (word ?? "");
};
const tokens = (n: string | undefined) => formatInt(Number(n));

const RULES: readonly Rule[] = [
  [/ has no tier yet;/, () => t("fallbackBlocks.ineligible.unrated")],
  [/ is (\w+); a \w+ needs (\w+) or better/, (m) => t("fallbackBlocks.ineligible.tierTooLow", { tier: tier(m[1]), min: tier(m[2]) })],
  [/ failed the tool-use probe/, () => t("fallbackBlocks.ineligible.toolsFailed")],
  [/ uses tools, and the catalogue /, () => t("fallbackBlocks.ineligible.toolsUnknown"), true],
  [/ failed the structured-output probe/, () => t("fallbackBlocks.ineligible.formatFailed")],
  [/ plans work, and the catalogue /, () => t("fallbackBlocks.ineligible.formatUnknown"), true],
  [/ needs image input, /, () => t("fallbackBlocks.ineligible.visionUnknown"), true],
  [/no context window is reported for .+?; a \w+ needs (\d+) tokens/, (m) => t("fallbackBlocks.ineligible.contextUnknown", { need: tokens(m[1]) }), true],
  [/ has a (\d+)-token context window; a \w+ needs (\d+)/, (m) => t("fallbackBlocks.ineligible.contextTooSmall", { have: tokens(m[1]), need: tokens(m[2]) })],
  [/ lost the start of a \d+-token prompt .+?; a \w+ needs (\d+)/, (m) => t("fallbackBlocks.ineligible.contextLost", { need: tokens(m[1]) })],
];

/** The reasons as sentences; text this does not know is shown as it came. */
export function ineligibleText(reason: string): string {
  const said: string[] = [];
  let fixable = false;
  for (const [pattern, say, inModels] of RULES) {
    const m = reason.match(pattern);
    if (!m) continue;
    said.push(say(m));
    fixable ||= inModels === true;
  }
  if (said.length === 0) return reason;
  if (fixable) said.push(t("fallbackBlocks.ineligible.fillIn", { page: t("nav.area.models.label") }));
  return said.join(" ");
}

/**
 * Why a model was proposed, or may not be used: the fixed English sentences of crates/aai-staffing
 * (propose.rs, check.rs; eligibility.rs has `ineligibleText`), aai-app jobs/hire.rs and commands/staffing/setup.rs, in the
 * chosen language. Several are joined with "; ". A part that is not recognised is shown as it is.
 */
import { ineligibleText } from "@/features/fallback-blocks/ineligible";
import { TIER_LABEL } from "@/features/fallback-blocks/logic";
import type { Tier } from "@/features/fallback-blocks/types";
import { formatUsd } from "@/lib/format";
import { formatNumber, t } from "@/lib/i18n";
import { ROLE_LABEL } from "@/lib/work";

type Rule = [RegExp, (...groups: string[]) => string];

const say = (key: string, params?: Record<string, string>) => t(`modelReasons.${key}`, params);
const tier = (label: string) => TIER_LABEL[label.toLowerCase() as Tier] ?? label;
const position = (p: string) => (Object.hasOwn(ROLE_LABEL, p) ? ROLE_LABEL[p as keyof typeof ROLE_LABEL] : p);
const num = (n: string) => formatNumber(Number(n));

/** Sentences that contain "; " themselves: matched before the text is split. */
const WHOLE: Rule[] = [
  [/^if every block above fails, (.+) waits and asks you; never a weaker model$/, (name) => say("askEnd", { name })],
  [/^No connected model is eligible for this (\w+); (.+) will wait and ask you rather than use a weaker model\.$/, (p, name) => say("noneEligible", { position: position(p), name })],
  [/^(\d+) models? across (\d+) providers?, best quality first; ends by asking you\.$/, (models, providers) => say("qualityFirst", { models: num(models), providers: num(providers) })],
  [/^(\d+) models? across (\d+) providers?, lowest cost first; ends by asking you\.$/, (models, providers) => say("costFirst", { models: num(models), providers: num(providers) })],
];

const PARTS: Rule[] = [
  // propose.rs build_steps, facts.rs Price::describe and ModelReviewStats::describe
  [/^Unrated tier$/, () => say("unrated")],
  [/^Unrated tier \(allowed by your override\)$/, () => say("unratedOverride")],
  [/^(\w+) tier$/, (label) => say("tier", { tier: tier(label) })],
  [/^(\w+) tier \(allowed by your override\)$/, (label) => say("tierOverride", { tier: tier(label) })],
  [/^any of (\d+) (.+) accounts$/, (count, provider) => say("anyAccount", { count: num(count), provider })],
  [/^on this computer, ([^;]+)$/, (account) => say("local", { account })],
  [/^account ([^;]+)$/, (account) => say("account", { account })],
  [/^(\d+) of (\d+) reviewed tasks accepted first time(?: \(\d+%\))?, (\d+) change requests, (\d+) failures$/, (accepted, reviewed, changes, failures) => say("reviews", { accepted: num(accepted), reviewed: num(reviewed), changes: num(changes), failures: num(failures) })],
  [/^only (\d+) reviews so far$/, (count) => say("fewReviews", { count: num(count) })],
  [/^runs locally, no per-token charge$/, () => say("free")],
  [/^free tier$/, () => say("freeTier")],
  [/^included in your subscription$/, () => say("subscription")],
  [/^\$([\d.]+) in \/ \$([\d.]+) out per million tokens$/, (input, output) => say("price", { input: formatUsd(Number(input)), output: formatUsd(Number(output)) })],
  [/^price unknown \(not counted as free\)$/, () => say("noPrice")],
  [/^same provider as step (\d+)$/, (n) => say("sameProvider", { n: num(n) })],
  [/^a different provider from the steps above$/, () => say("otherProvider")],
  [/^local model, kept last for a (\w+)$/, (p) => say("keptLast", { position: position(p) })],
  // eligibility.rs unknown_model, check.rs resolve
  [/^(\S+) is not offered by any connected account$/, (key) => say("gone", { model: key.slice(key.indexOf("/") + 1) })],
  [/^this account is not connected any more; pick another one$/, () => say("accountGone")],
  [/^this account is not on this computer; use a normal Try block$/, () => say("notLocal")],
  // aai-app jobs/hire.rs
  [/^the connection is not ready \([\w ]+\)$/, () => say("notReady")],
  [/^this job needs a (\w+) model or better; this one is (\w+)$/, (need, have) => say("jobTier", { tier: tier(need), have: tier(have) })],
  // src-tauri commands/staffing/setup.rs status_message
  [/^The sign-in or key is missing or was rejected\.$/, () => say("signIn")],
  [/^The usage limit or credit is used up for now\.$/, () => say("limitReached")],
  [/^The model is not in the latest listing, or the service is down\.$/, () => say("unavailable")],
  [/^The connection is turned off\.$/, () => say("disabled")],
];

function match(rules: readonly Rule[], text: string): string | null {
  for (const [re, pick] of rules) {
    const m = re.exec(text);
    if (m) return pick(...m.slice(1).map((g) => g ?? ""));
  }
  return null;
}

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/**
 * Split at "; " and say each piece. Some sentences have a "; " of their own, so the longest run of
 * pieces that is a known sentence is taken. What is left goes to `ineligibleText`, whose answers are
 * whole sentences; it returns text it does not know as it came.
 */
function sayList(text: string): string {
  const pieces = text.split("; ");
  let out = "";
  let rest: string[] = [];
  const add = (said: string, sentence: boolean) => {
    if (out === "") out = said;
    else if (out.endsWith(".")) out += ` ${capital(said)}`;
    else out += sentence ? `. ${said}` : `; ${said}`;
  };
  const flush = () => {
    if (rest.length === 0) return;
    const raw = rest.join("; ");
    const said = ineligibleText(raw);
    add(said, said !== raw);
    rest = [];
  };
  for (let i = 0; i < pieces.length; ) {
    let taken = 1;
    let said: string | null = null;
    for (let n = Math.min(2, pieces.length - i); n >= 1 && said === null; n -= 1) {
      said = match(PARTS, pieces.slice(i, i + n).join("; "));
      if (said !== null) taken = n;
    }
    if (said === null) rest.push(pieces[i] ?? "");
    else {
      flush();
      add(out === "" ? capital(said) : said, false);
    }
    i += taken;
  }
  flush();
  return out;
}

/** The text to show. Never throws. */
export function modelReason(raw: string): string {
  const text = raw.trim();
  return match(WHOLE, text) ?? sayList(text);
}

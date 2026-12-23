/**
 * Pure logic for the fallback-chain editor: labels, validation, editing
 * operations, drag targets, proposal diffs and the undo stack. No React, no I/O.
 */
import type {
  ChainProposal,
  ChainStep,
  EligibilityReport,
  EndStep,
  FailureCondition,
  FallbackChain,
  ModelOption,
  Tier,
  TryStep,
  TryTarget,
} from "./types";
import { FAILURE_CONDITIONS } from "./types";
import { localizeFields, plural, t } from "@/lib/i18n";
import { modelReason } from "@/lib/modelReasons";

export const MAX_ATTEMPTS = 5;
export const MAX_WAIT_SECONDS = 3600;
export const MAX_STEPS = 20;
export const DEFAULT_WAIT_SECONDS = 30;
export const HISTORY_LIMIT = 100;

// ---- Labels -------------------------------------------------------------------

export const TIER_LABEL: Record<Tier, string> = {
  frontier: "Frontier",
  strong: "Strong",
  standard: "Standard",
  light: "Light",
  unrated: "Unrated",
};
localizeFields(TIER_LABEL, "fallbackBlocks.tier", ["frontier", "strong", "standard", "light", "unrated"]);

/** Higher is more capable. Unrated sorts lowest but is not treated as weak by the editor. */
export const TIER_RANK: Record<Tier, number> = { frontier: 4, strong: 3, standard: 2, light: 1, unrated: 0 };

export const CONDITION_LABEL: Record<FailureCondition, string> = {
  rate_limited: "Rate limited",
  out_of_credits: "Out of credits",
  usage_limit: "Usage limit reached",
  sign_in: "Sign-in problem",
  provider_down: "AI service is down",
  model_unavailable: "Model unavailable",
  network: "Network problem",
  server_error: "Server error",
  any: "Any problem",
};
localizeFields(CONDITION_LABEL, "fallbackBlocks.condition", [...FAILURE_CONDITIONS]);

export const CONDITION_HINT: Record<FailureCondition, string> = {
  rate_limited: "The AI service asks us to slow down for a while.",
  out_of_credits: "The account has no credit or quota left.",
  usage_limit: "A plan or monthly limit for this account is used up.",
  sign_in: "The key or sign-in for the account is missing or rejected.",
  provider_down: "The AI service is not answering.",
  model_unavailable: "The AI service no longer offers this model on the account.",
  network: "This computer could not reach the AI service, or it took too long.",
  server_error: "The AI service answered with an error on its side.",
  any: "Every kind of problem moves on to the next block.",
};
localizeFields(CONDITION_HINT, "fallbackBlocks.conditionHint", [...FAILURE_CONDITIONS]);

export const STEP_LABEL: Record<ChainStep["type"], string> = {
  try: "Try",
  wait: "Wait",
  ask_owner: "Ask me",
  stop: "Stop",
};
localizeFields(STEP_LABEL, "fallbackBlocks.step", ["try", "wait", "ask_owner", "stop"]);

/**
 * The block list's keyboard model, shown as a visible hint line under the toolbar
 * (the buttons inside a block are not Tab stops, so sighted keyboard users need it).
 */
export const KEYBOARD_HINTS: readonly { keys: readonly string[]; action: string }[] = [
  { keys: ["↑", "↓"], action: "select a block" },
  { keys: ["Alt+↑", "Alt+↓"], action: "move it" },
  { keys: ["Delete"], action: "remove it" },
  { keys: ["A"], action: "add a block" },
  { keys: ["Ctrl+Z"], action: "undo" },
];
KEYBOARD_HINTS.forEach((h, i) => localizeFields(h, `fallbackBlocks.keyHint${i}`, ["action"]));

/** The same keyboard model as one sentence, for the block list's accessible name. */
export function keyboardHintText(): string {
  return KEYBOARD_HINTS.map((h) => `${h.keys.join(t("fallbackBlocks.keyOr"))}: ${h.action}`).join(", ");
}

/** What is announced when a block is removed; the removal is immediate, so say how to take it back. */
export function removedMessage(description: string): string {
  return t("fallbackBlocks.removed", { description });
}

/** Spoken prefix that tells an error from a warning without relying on colour. */
export const SEVERITY_LABEL: Record<Severity, string> = {
  error: "Error",
  warning: "Warning",
};
localizeFields(SEVERITY_LABEL, "fallbackBlocks.severity", ["error", "warning"]);

/** Map a 1 (light) to 5 (frontier) model rating, as stored in the model registry, to a tier. */
export function tierFromRating(rating: number | null | undefined): Tier {
  if (rating == null || !Number.isFinite(rating)) return "unrated";
  if (rating >= 5) return "frontier";
  if (rating >= 4) return "strong";
  if (rating >= 3) return "standard";
  if (rating >= 1) return "light";
  return "unrated";
}

/** Which editor condition a classified provider failure (lib/failures.ts kinds) falls under, if any. */
export function conditionForFailureKind(kind: string): FailureCondition | null {
  switch (kind) {
    case "rate_limited":
      return "rate_limited";
    case "quota_exhausted":
      return "out_of_credits";
    case "auth":
    case "missing_credential":
    case "credential_store":
      return "sign_in";
    case "model_not_found":
      return "model_unavailable";
    case "network":
    case "timeout":
      return "network";
    case "server":
      return "server_error";
    default:
      return null;
  }
}

export function formatSeconds(seconds: number): string {
  if (seconds < 60) return t("fallbackBlocks.seconds", { s: seconds });
  const m = Math.floor(seconds / 60);
  const s = seconds % 60;
  return s === 0 ? t("fallbackBlocks.minutes", { m }) : t("fallbackBlocks.minutesSeconds", { m, s });
}

// ---- Step helpers -----------------------------------------------------------------

export const isEnd = (step: ChainStep): step is EndStep => step.type === "ask_owner" || step.type === "stop";
export const isTry = (step: ChainStep): step is TryStep => step.type === "try";

let counter = 0;
/** A new block id. Unique within a session; the backend may replace it. */
export function makeId(): string {
  counter += 1;
  const random = typeof crypto !== "undefined" && "randomUUID" in crypto ? crypto.randomUUID().slice(0, 8) : Math.random().toString(36).slice(2, 10);
  return `b-${random}-${counter}`;
}

/** The model option a Try target points at, if it is still in the list. */
export function findOption(models: readonly ModelOption[], target: TryTarget): ModelOption | undefined {
  if (target.kind === "provider") {
    const matches = models.filter((m) => !m.local && m.provider === target.provider && m.model_id === target.model_id);
    return matches.find((m) => m.available) ?? matches[0];
  }
  return models.find((m) => m.account_id === target.account_id && m.model_id === target.model_id);
}

/** Tier of the model a Try target points at; null when the model is not in the list. */
export function tierOf(models: readonly ModelOption[], target: TryTarget): Tier | null {
  if (target.kind === "provider") {
    // Accounts may rate the same model differently; the block shows the best rating it can get.
    const matches = models.filter((m) => !m.local && m.provider === target.provider && m.model_id === target.model_id);
    if (matches.length === 0) return null;
    return matches.reduce<Tier>((best, m) => (TIER_RANK[m.tier] > TIER_RANK[best] ? m.tier : best), "unrated");
  }
  return findOption(models, target)?.tier ?? null;
}

/** Accounts that offer the same model as this target, for the account picker. */
export function accountsFor(models: readonly ModelOption[], target: TryTarget): ModelOption[] {
  const option = findOption(models, target);
  const provider = target.kind === "provider" ? target.provider : option?.provider;
  if (provider == null) return [];
  return models.filter((m) => m.provider === provider && m.model_id === target.model_id && m.local === (target.kind === "local"));
}

export function targetTitle(models: readonly ModelOption[], target: TryTarget): string {
  return findOption(models, target)?.display_name ?? target.model_id;
}

export function targetAccountLabel(models: readonly ModelOption[], target: TryTarget): string {
  const option = findOption(models, target);
  if (target.kind === "provider") return t("fallbackBlocks.anyAccount", { provider: option?.provider_name ?? target.provider });
  if (target.kind === "local") return option ? t("fallbackBlocks.onThisComputerNamed", { account: option.account_name }) : t("fallbackBlocks.onThisComputer");
  return option?.account_name ?? t("fallbackBlocks.accountNotFound");
}

/** A new Try block for a palette choice. Local models get the local variant. */
export function tryFromOption(option: ModelOption, useAccount: boolean, id: string = makeId()): TryStep {
  const target: TryTarget = option.local
    ? { kind: "local", account_id: option.account_id, model_id: option.model_id }
    : useAccount
      ? { kind: "account", account_id: option.account_id, model_id: option.model_id }
      : { kind: "provider", provider: option.provider, model_id: option.model_id };
  return { id, type: "try", target, max_attempts: 2, on_failure: ["any"] };
}

/** One sentence for announcements and the step's accessible name. */
export function describeStep(step: ChainStep, models: readonly ModelOption[]): string {
  switch (step.type) {
    case "try":
      return t("fallbackBlocks.describeTry", { model: targetTitle(models, step.target), account: targetAccountLabel(models, step.target) });
    case "wait":
      return t("fallbackBlocks.describeWait", { time: formatSeconds(step.seconds) });
    case "ask_owner":
      return STEP_LABEL.ask_owner;
    case "stop":
      return STEP_LABEL.stop;
  }
}

// ---- Normalising ------------------------------------------------------------------

/** Conditions deduplicated and in their canonical order. */
export function normaliseConditions(conditions: readonly FailureCondition[]): FailureCondition[] {
  const set = new Set(conditions);
  return FAILURE_CONDITIONS.filter((c) => set.has(c));
}

/** Unique, non-empty ids and canonical conditions. Used on load and when accepting a proposal. */
export function normaliseSteps(steps: readonly ChainStep[], newId: () => string = makeId): ChainStep[] {
  const seen = new Set<string>();
  return steps.map((step) => {
    let id = step.id;
    if (!id || seen.has(id)) id = newId();
    seen.add(id);
    if (step.type === "try") return { ...step, id, on_failure: normaliseConditions(step.on_failure) };
    return { ...step, id };
  });
}

// ---- Validation -------------------------------------------------------------------

export type Severity = "error" | "warning";

export interface Issue {
  /** null for problems with the chain as a whole. */
  stepId: string | null;
  severity: Severity;
  message: string;
}

/** Index of the next block after `index` that is not a wait, or -1. */
function nextNonWait(steps: readonly ChainStep[], index: number): number {
  for (let i = index + 1; i < steps.length; i += 1) if (steps[i]?.type !== "wait") return i;
  return -1;
}

/**
 * Every problem with the chain. Errors block saving; warnings do not.
 * `eligibility` is the latest report for exactly these steps, or null when none is known.
 */
export function validateChain(steps: readonly ChainStep[], models: readonly ModelOption[], eligibility: EligibilityReport | null): Issue[] {
  const issues: Issue[] = [];
  const add = (stepId: string | null, severity: Severity, message: string) => issues.push({ stepId, severity, message });

  if (!steps.some(isTry)) add(null, "error", t("fallbackBlocks.needTry"));
  if (steps.length > MAX_STEPS) add(null, "error", t("fallbackBlocks.tooMany", { max: MAX_STEPS }));
  const endCount = steps.filter(isEnd).length;
  if (endCount === 0 && steps.length > 0) add(null, "error", t("fallbackBlocks.needEnd"));

  steps.forEach((step, i) => {
    const last = i === steps.length - 1;
    if (isEnd(step)) {
      if (!last) add(step.id, "error", t("fallbackBlocks.endNotLast", { block: STEP_LABEL[step.type] }));
      return;
    }
    if (step.type === "wait") {
      if (!Number.isInteger(step.seconds) || step.seconds < 1 || step.seconds > MAX_WAIT_SECONDS) {
        add(step.id, "error", t("fallbackBlocks.waitRange", { max: formatSeconds(MAX_WAIT_SECONDS) }));
      }
      if (i === 0) add(step.id, "error", t("fallbackBlocks.waitFirst"));
      else if (steps[i - 1]?.type === "wait") add(step.id, "warning", t("fallbackBlocks.waitTwice"));
      const next = steps[i + 1];
      if (next === undefined || isEnd(next)) add(step.id, "warning", t("fallbackBlocks.waitUseless"));
      return;
    }
    // Try block.
    if (!Number.isInteger(step.max_attempts) || step.max_attempts < 1 || step.max_attempts > MAX_ATTEMPTS) {
      add(step.id, "error", t("fallbackBlocks.attemptsRange", { max: MAX_ATTEMPTS }));
    }
    const option = findOption(models, step.target);
    if (!option) {
      add(step.id, "error", t("fallbackBlocks.targetGone"));
    } else if (step.target.kind === "local" && !option.local) {
      add(step.id, "error", t("fallbackBlocks.notLocal"));
    } else if (!option.available) {
      add(step.id, "warning", t("fallbackBlocks.unavailable"));
    }
    const next = nextNonWait(steps, i);
    const nextStep = next >= 0 ? steps[next] : undefined;
    if (nextStep && isTry(nextStep) && step.on_failure.length === 0) {
      add(step.id, "error", t("fallbackBlocks.needConditions"));
    }
    if (step.on_failure.includes("any") && step.on_failure.length > 1) {
      add(step.id, "warning", t("fallbackBlocks.anyCovers"));
    }
    // Same rules as aai-staffing `validate_chain`: a repeat anywhere is an error, and so is an
    // account block for a model an earlier "any account" block of its provider already tries.
    const target = step.target;
    const earlier = steps.slice(0, i).filter(isTry);
    const repeat = earlier.findIndex((s) => targetKey(s.target) === targetKey(target));
    if (repeat >= 0) {
      add(step.id, "error", t("fallbackBlocks.duplicate", { n: steps.indexOf(earlier[repeat]!) + 1 }));
    } else if (target.kind !== "provider" && option && !option.local) {
      const loop = earlier.find((s) => s.target.kind === "provider" && s.target.provider === option.provider && s.target.model_id === target.model_id);
      if (loop) add(step.id, "error", t("fallbackBlocks.loop", { n: steps.indexOf(loop) + 1, provider: option.provider_name }));
    }
    const verdict = eligibility?.steps[step.id];
    // Kept by the owner's earlier choice: the warnings they accepted stay listed.
    if (verdict?.eligible && verdict.owner_choice === true && verdict.reason) add(step.id, "warning", t("ownerChoice.mayNotWork", { reason: modelReason(verdict.reason) }));
    if (verdict && !verdict.eligible) {
      const reason = (verdict.reason && modelReason(verdict.reason)) ?? t("fallbackBlocks.notAllowedRole");
      // Only advice against it: the owner's choice, kept with a warning (confirmed on save).
      if (verdict.advice === true) add(step.id, "warning", t("ownerChoice.mayNotWork", { reason }));
      else add(step.id, "error", reason);
    }
  });
  return issues;
}

/**
 * Try blocks only advice is against, per the latest report, with the model's name and the warning:
 * saving them needs the owner's confirmation.
 */
export function warnedSteps(steps: readonly ChainStep[], eligibility: EligibilityReport | null, models: readonly ModelOption[] = []): { id: string; name: string; warning: string }[] {
  return steps.flatMap((s) => {
    if (!isTry(s)) return [];
    const v = eligibility?.steps[s.id];
    if (!v || v.eligible || v.advice !== true) return [];
    return [{ id: s.id, name: targetTitle(models, s.target), warning: (v.reason && modelReason(v.reason)) ?? t("fallbackBlocks.notAllowedRole") }];
  });
}

/** What the backend counts as one target: the account (account and local blocks alike) or "any account" of the provider, plus the model. */
function targetKey(t: TryTarget): string {
  return t.kind === "provider" ? `provider:${t.provider}:${t.model_id}` : `account:${t.account_id}:${t.model_id}`;
}

export function sameTarget(a: TryTarget, b: TryTarget): boolean {
  if (a.kind !== b.kind || a.model_id !== b.model_id) return false;
  if (a.kind === "provider" && b.kind === "provider") return a.provider === b.provider;
  if (a.kind !== "provider" && b.kind !== "provider") return a.account_id === b.account_id;
  return false;
}

export type SaveReadiness = { ok: true } | { ok: false; reason: string };

/**
 * Whether the chain may be saved: no errors, and an eligibility report that
 * belongs to these exact steps and covers every Try block.
 */
export function saveReadiness(steps: readonly ChainStep[], issues: readonly Issue[], eligibility: EligibilityReport | null, eligibilityFresh: boolean): SaveReadiness {
  const errors = issues.filter((i) => i.severity === "error");
  if (errors.length > 0) return { ok: false, reason: plural("fallbackBlocks.fixProblems", errors.length) };
  if (!eligibility || !eligibilityFresh) return { ok: false, reason: t("fallbackBlocks.checking") };
  const unchecked = steps.filter((s) => isTry(s) && !eligibility.steps[s.id]);
  if (unchecked.length > 0) return { ok: false, reason: t("fallbackBlocks.unchecked") };
  return { ok: true };
}

/**
 * Verdicts from a report made for `checked` that still apply to `current`:
 * those of blocks that have not changed since. Edited or new blocks have no
 * verdict until the next report, so a block is never shown as allowed for a
 * model it no longer uses.
 */
export function carryVerdicts(report: EligibilityReport, checked: readonly ChainStep[], current: readonly ChainStep[]): EligibilityReport {
  const before = new Map(checked.map((s) => [s.id, JSON.stringify(s)]));
  const steps: EligibilityReport["steps"] = {};
  for (const s of current) {
    const v = report.steps[s.id];
    if (v && before.get(s.id) === JSON.stringify(s)) steps[s.id] = v;
  }
  return { minimum_tier: report.minimum_tier, steps };
}

/** A key that changes whenever the saved content of the chain changes. */
export function chainKey(steps: readonly ChainStep[]): string {
  return JSON.stringify(steps);
}

/**
 * The change to report after an edit: the chain and its key when `steps`
 * differ from the last reported key, null when nothing changed.
 */
export function chainChange(lastKey: string, steps: readonly ChainStep[], employeeId: string): { key: string; chain: FallbackChain } | null {
  const key = chainKey(steps);
  if (key === lastKey) return null;
  return { key, chain: { version: 1, employee_id: employeeId, steps: [...steps] } };
}

// ---- Editing --------------------------------------------------------------------

function endIndex(steps: readonly ChainStep[]): number {
  const i = steps.findIndex(isEnd);
  return i < 0 ? steps.length : i;
}

/**
 * Move the block at `from` so that it ends up at index `to`. The end block
 * stays last: other blocks cannot pass it and it cannot be moved.
 * Returns the same array when nothing changes.
 */
export function moveStep(steps: readonly ChainStep[], from: number, to: number): ChainStep[] {
  const step = steps[from];
  if (!step || isEnd(step)) return steps as ChainStep[];
  const limit = endIndex(steps) - 1; // last index a movable block may take
  const target = Math.max(0, Math.min(to, limit));
  if (target === from) return steps as ChainStep[];
  const next = steps.slice();
  next.splice(from, 1);
  next.splice(target, 0, step);
  return next;
}

/**
 * Insert a block at `index`. An end block replaces any existing end block and
 * goes last; other blocks are kept above the end block.
 * Returns the new steps and the index the block landed at.
 */
export function insertStep(steps: readonly ChainStep[], index: number, step: ChainStep): { steps: ChainStep[]; index: number } {
  if (isEnd(step)) {
    const next: ChainStep[] = steps.filter((s) => !isEnd(s));
    next.push(step);
    return { steps: next, index: next.length - 1 };
  }
  const at = Math.max(0, Math.min(index, endIndex(steps)));
  const next = steps.slice();
  next.splice(at, 0, step);
  return { steps: next, index: at };
}

export function removeStep(steps: readonly ChainStep[], index: number): ChainStep[] {
  if (index < 0 || index >= steps.length) return steps as ChainStep[];
  return steps.filter((_, i) => i !== index);
}

export function updateStep(steps: readonly ChainStep[], id: string, update: (step: ChainStep) => ChainStep): ChainStep[] {
  let changed = false;
  const next = steps.map((s) => {
    if (s.id !== id) return s;
    const u = update(s);
    if (u !== s) changed = true;
    return u;
  });
  return changed ? next : (steps as ChainStep[]);
}

export function addCondition(step: TryStep, condition: FailureCondition): TryStep {
  if (step.on_failure.includes(condition)) return step;
  return { ...step, on_failure: normaliseConditions([...step.on_failure, condition]) };
}

export function removeCondition(step: TryStep, condition: FailureCondition): TryStep {
  if (!step.on_failure.includes(condition)) return step;
  return { ...step, on_failure: step.on_failure.filter((c) => c !== condition) };
}

/** Index after which a new block from the palette goes: below the focused block, else above the end. */
export function insertionIndex(steps: readonly ChainStep[], focused: number | null): number {
  if (focused == null || focused < 0 || focused >= steps.length) return endIndex(steps);
  return Math.min(focused + 1, endIndex(steps));
}

// ---- Pointer drag ---------------------------------------------------------------

/**
 * Where a dragged block lands. `midpoints` are the vertical centres of every
 * block in display order (including the dragged one); `y` is the pointer.
 * Returns the `to` index for `moveStep`.
 */
export function dropTarget(midpoints: readonly number[], y: number, from: number): number {
  let slot = 0;
  for (const m of midpoints) if (y > m) slot += 1;
  return slot > from ? slot - 1 : slot;
}

// ---- Proposal diff -----------------------------------------------------------------

export type DiffKind = "same" | "changed" | "added" | "removed" | "moved";

export interface DiffEntry {
  kind: DiffKind;
  before: ChainStep | null;
  after: ChainStep | null;
  /** Why the proposal has this step; null for removed steps or when no reason was given. */
  reason: string | null;
  /** Plain-language field changes for "changed" and "moved". */
  changes: string[];
}

/** What makes two steps "the same block" for diffing: type and, for Try, its model and account. */
export function identityKey(step: ChainStep): string {
  if (step.type !== "try") return step.type;
  const tg = step.target;
  return `try:${tg.kind}:${tg.kind === "provider" ? tg.provider : tg.account_id}:${tg.model_id}`;
}

function conditionList(cs: readonly FailureCondition[]): string {
  return cs.length === 0 ? t("fallbackBlocks.nothing") : cs.map((c) => CONDITION_LABEL[c]).join(", ");
}

export function stepChanges(before: ChainStep, after: ChainStep): string[] {
  const out: string[] = [];
  if (before.type === "try" && after.type === "try") {
    if (before.max_attempts !== after.max_attempts) out.push(t("fallbackBlocks.attemptsChange", { from: before.max_attempts, to: after.max_attempts }));
    const b = normaliseConditions(before.on_failure);
    const a = normaliseConditions(after.on_failure);
    if (b.join() !== a.join()) out.push(t("fallbackBlocks.conditionsChange", { now: conditionList(a), was: conditionList(b) }));
  } else if (before.type === "wait" && after.type === "wait" && before.seconds !== after.seconds) {
    out.push(t("fallbackBlocks.waitChange", { from: formatSeconds(before.seconds), to: formatSeconds(after.seconds) }));
  }
  return out;
}

/**
 * Compare the current steps with a proposal, in proposal order, with removed
 * steps listed where they used to be. Blocks that only changed position are "moved".
 */
export function diffChains(current: readonly ChainStep[], proposal: ChainProposal): DiffEntry[] {
  const a = current.map(identityKey);
  const b = proposal.steps.map(identityKey);
  // Longest common subsequence table.
  const lcs: number[][] = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0));
  for (let i = a.length - 1; i >= 0; i -= 1) {
    for (let j = b.length - 1; j >= 0; j -= 1) {
      lcs[i]![j] = a[i] === b[j] ? lcs[i + 1]![j + 1]! + 1 : Math.max(lcs[i + 1]![j]!, lcs[i]![j + 1]!);
    }
  }
  const reasonFor = (s: ChainStep) => proposal.reasons[s.id] ?? null;
  const entries: DiffEntry[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      const before = current[i]!;
      const after = proposal.steps[j]!;
      const changes = stepChanges(before, after);
      entries.push({ kind: changes.length > 0 ? "changed" : "same", before, after, reason: reasonFor(after), changes });
      i += 1;
      j += 1;
    } else if (i < a.length && (j >= b.length || lcs[i + 1]![j]! >= lcs[i]![j + 1]!)) {
      // On a tie the old block is listed first, so removals read before their replacements.
      entries.push({ kind: "removed", before: current[i]!, after: null, reason: null, changes: [] });
      i += 1;
    } else {
      const after = proposal.steps[j]!;
      entries.push({ kind: "added", before: null, after, reason: reasonFor(after), changes: [] });
      j += 1;
    }
  }
  // Pair a removal with an addition of the same block: that block moved.
  const out: DiffEntry[] = [];
  const consumed = new Set<DiffEntry>();
  for (const e of entries) {
    if (e.kind !== "added" || !e.after) continue;
    const key = identityKey(e.after);
    const removed = entries.find((r) => r.kind === "removed" && !consumed.has(r) && r.before && identityKey(r.before) === key);
    if (removed?.before) {
      consumed.add(removed);
      e.kind = "moved";
      e.before = removed.before;
      e.changes = stepChanges(removed.before, e.after);
    }
  }
  for (const e of entries) if (!consumed.has(e)) out.push(e);
  return out;
}

export function diffHasChanges(diff: readonly DiffEntry[]): boolean {
  return diff.some((d) => d.kind !== "same");
}

// ---- Undo stack -----------------------------------------------------------------

export interface History<T> {
  past: T[];
  present: T;
  future: T[];
  /** Consecutive edits with the same key (typing in one field) become one undo step. */
  lastKey: string | null;
}

export function createHistory<T>(present: T): History<T> {
  return { past: [], present, future: [], lastKey: null };
}

export function pushHistory<T>(h: History<T>, next: T, key: string | null = null, limit: number = HISTORY_LIMIT): History<T> {
  if (Object.is(next, h.present)) return h;
  if (key !== null && key === h.lastKey) return { ...h, present: next, future: [] };
  const past = [...h.past, h.present];
  if (past.length > limit) past.splice(0, past.length - limit);
  return { past, present: next, future: [], lastKey: key };
}

export function undo<T>(h: History<T>): History<T> {
  const prev = h.past[h.past.length - 1];
  if (h.past.length === 0) return h;
  return { past: h.past.slice(0, -1), present: prev as T, future: [h.present, ...h.future], lastKey: null };
}

export function redo<T>(h: History<T>): History<T> {
  if (h.future.length === 0) return h;
  const [next, ...rest] = h.future;
  return { past: [...h.past, h.present], present: next as T, future: rest, lastKey: null };
}

export const canUndo = <T>(h: History<T>) => h.past.length > 0;
export const canRedo = <T>(h: History<T>) => h.future.length > 0;

// ---- Palette ------------------------------------------------------------------------

export interface PaletteModel {
  model_id: string;
  display_name: string;
  /** Best tier any account gives this model. */
  tier: Tier;
  local: boolean;
  /** Every account offering it, available ones first. */
  accounts: ModelOption[];
}

export interface PaletteGroup {
  provider: string;
  provider_name: string;
  local: boolean;
  models: PaletteModel[];
}

/** Models grouped by provider (local providers last), filtered by a search over names, ids and accounts. */
export function groupPalette(models: readonly ModelOption[], search: string): PaletteGroup[] {
  const terms = search.toLowerCase().split(/\s+/).filter(Boolean);
  const groups = new Map<string, PaletteGroup>();
  for (const m of models) {
    const hay = `${m.display_name} ${m.model_id} ${m.provider_name} ${m.account_name} ${TIER_LABEL[m.tier]}`.toLowerCase();
    if (!terms.every((term) => hay.includes(term))) continue;
    const gKey = `${m.local ? "local" : "remote"}:${m.provider}`;
    let g = groups.get(gKey);
    if (!g) {
      g = { provider: m.provider, provider_name: m.provider_name, local: m.local, models: [] };
      groups.set(gKey, g);
    }
    let pm = g.models.find((x) => x.model_id === m.model_id);
    if (!pm) {
      pm = { model_id: m.model_id, display_name: m.display_name, tier: m.tier, local: m.local, accounts: [] };
      g.models.push(pm);
    }
    if (TIER_RANK[m.tier] > TIER_RANK[pm.tier]) pm.tier = m.tier;
    pm.accounts.push(m);
  }
  const out = [...groups.values()];
  for (const g of out) {
    g.models.sort((x, y) => TIER_RANK[y.tier] - TIER_RANK[x.tier] || x.display_name.localeCompare(y.display_name));
    for (const pm of g.models) pm.accounts.sort((x, y) => Number(y.available) - Number(x.available) || x.account_name.localeCompare(y.account_name));
  }
  out.sort((x, y) => Number(x.local) - Number(y.local) || x.provider_name.localeCompare(y.provider_name));
  return out;
}

/** Whether a tier is below the role's minimum. Unrated models are never judged here; the backend decides. */
export function belowMinimum(tier: Tier, minimum: Tier | null): boolean {
  if (minimum == null || tier === "unrated") return false;
  return TIER_RANK[tier] < TIER_RANK[minimum];
}

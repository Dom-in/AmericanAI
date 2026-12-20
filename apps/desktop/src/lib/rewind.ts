/**
 * Rewind presentation: which transcript message ends which step, whether a
 * run can be rewound, and labels. No JSX; unit tested in `rewind.test.ts`.
 */
import type { Role, RunSummary } from "./api";
import { REWINDABLE, type RewindAction, type SideEffectKind } from "./api-rewind";
import { t } from "./i18n";
import type { WorkTone as Tone } from "./work";

/**
 * Step number per transcript message: a model turn (assistant message) starts
 * the next step; every other message gets `null`. Matches aai-runtime, where
 * step N is the N-th assistant message.
 */
export function stepNumbers(transcript: readonly { role: Role }[]): (number | null)[] {
  let step = 0;
  return transcript.map((m) => (m.role === "assistant" ? ++step : null));
}

/** Steps a run can be rewound to: every step before its last one, and the start (0). */
export function rewindTargets(transcript: readonly { role: Role }[]): number[] {
  const last = stepNumbers(transcript).reduce<number>((n, s) => (s ?? n), 0);
  return Array.from({ length: last }, (_, i) => i);
}

/** A run can be rewound while nothing drives it and it holds no call for a decision. */
export function canRewind(run: Pick<RunSummary, "status" | "executing">): boolean {
  return !run.executing && REWINDABLE.includes(run.status);
}

export const ACTION_TONE: Record<RewindAction, Tone> = { restore: "accent", remove: "danger", keep: "neutral", unknown: "warn" };
export const actionLabel = (a: RewindAction) => t(`rewind.action.${a}`);
export const sideEffectLabel = (k: SideEffectKind) => t(`rewind.kind.${k}`);

/** Query-key root for rewind queries. */
export const REWIND_KEY = ["rewind"] as const;

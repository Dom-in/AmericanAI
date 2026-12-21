/**
 * How hard a model thinks (aai-app `thinking`, aai-gateway `effort`).
 * Same mirroring rules as `api.ts`. Only levels the current model is known to
 * accept are listed; a fallback model gets the nearest level it has, or none.
 */
import { call, type EmployeeId, type IsoDateTime } from "./api";

/** `aai_gateway::Effort`, weakest first. */
export type ThinkingLevel = "minimal" | "low" | "medium" | "high" | "xhigh" | "max";

/** `ThinkingScope`: everything one employee does, or one conversation with a model. */
export type ThinkingScope = { scope: "employee"; id: EmployeeId } | { scope: "conversation"; id: string };

/** `ThinkingChange`: a model call that got another level than asked for. */
export interface ThinkingChange {
  at: IsoDateTime;
  model_id: string;
  asked: ThinkingLevel;
  /** `null`: the model has no such setting, so nothing was sent. */
  used: ThinkingLevel | null;
}

/** `ThinkingView`. */
export interface ThinkingView {
  /** The owner's choice; `null` is the provider's own default. */
  level: ThinkingLevel | null;
  /** What the current model accepts, weakest first. Empty: not known, so nothing to choose. */
  levels: ThinkingLevel[];
  default_level: ThinkingLevel | null;
  /** What the current model gets for `level`. */
  used: ThinkingLevel | null;
  /** The model, or the vendor program, the levels belong to. */
  model: string | null;
  /** What more thinking costs: billed tokens, time on this PC, or the plan's limits. */
  cost: "tokens" | "local" | "plan";
  last_change: ThinkingChange | null;
}

export const thinkingApi = {
  get: (scope: ThinkingScope) => call<ThinkingView>("thinking_get", { scope }),
  /** `null` goes back to the provider's own default. */
  set: (scope: ThinkingScope, level: ThinkingLevel | null) => call<ThinkingView>("thinking_set", { scope, level }),
};

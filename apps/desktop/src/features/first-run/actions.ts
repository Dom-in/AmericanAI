/**
 * What the buttons of the guided start do. Each returns the result or a
 * `Problem` that says what happened and what helps. None of them sends a
 * message or calls a model: connecting only lists an account's models.
 */
import type { DiscoveryReport, LocalProbe, NewAccount, ProviderAccount, ProviderDescriptor } from "@/lib/api";
import { toAppError } from "@/lib/api";
import type { RunReason, RunStatusLine } from "@/lib/api-run-status";
import type { SimpleStarted, SimpleStartRequest, StartAi, StartModel } from "@/lib/api-simple-start";
import { failureCopy } from "@/lib/failures";
import { t } from "@/lib/i18n";
import type { StartOption } from "./flow";
import type { Chosen, Problem } from "./types";

/** The part of the backend used here (tests pass fakes). */
export interface StartBackend {
  addAccount: (a: NewAccount) => Promise<ProviderAccount>;
  removeAccount: (id: string) => Promise<unknown>;
  discover: (id: string) => Promise<DiscoveryReport>;
  models: () => Promise<StartModel[]>;
  begin: (r: SimpleStartRequest) => Promise<SimpleStarted>;
  /** Gives an employee made without an AI the one connected since. */
  connect: (employeeId: string, ai: StartAi) => Promise<unknown>;
  /** Lets employees use the owner's ChatGPT plan, or takes that back. */
  allowPlan: (accountId: string, allowed: boolean) => Promise<unknown>;
}

export type Outcome<T> = { ok: true; value: T } | { ok: false; problem: Problem };
const ok = <T>(value: T): Outcome<T> => ({ ok: true, value });
const no = (title: string, detail: string, fix: Problem["fix"]): Outcome<never> => ({ ok: false, problem: { title, detail, fix } });

/**
 * Add the account, list its models and choose the best one. When it cannot be
 * used it is taken away again, so trying once more does not leave a second one.
 */
async function connect(b: StartBackend, account: NewAccount, name: string, fix: Problem["fix"]): Promise<Outcome<Chosen>> {
  const title = t("firstRun.problem.connect", { name });
  let added: ProviderAccount;
  try {
    added = await b.addAccount(account);
  } catch (e) {
    return no(title, toAppError(e).message, "retry");
  }
  let problem: Outcome<never>;
  try {
    await b.discover(added.id);
    const best = (await b.models()).find((m) => m.account_id === added.id);
    if (best) return ok({ accountId: added.id, modelId: best.model_id });
    problem = no(title, t("firstRun.problem.noModels", { name }), fix);
  } catch (e) {
    const err = toAppError(e);
    const copy = failureCopy(err.providerKind);
    if (err.providerKind === "auth") problem = no(t("firstRun.problem.keyRefused", { name }), t("firstRun.problem.keyRefusedDetail"), "other_key");
    else if (err.providerKind === "network" || err.providerKind === "timeout") problem = no(t("firstRun.problem.noAnswer", { name }), t("firstRun.problem.noAnswerDetail"), "retry");
    else problem = no(title, `${copy.title}. ${err.message}`, fix);
  }
  try {
    await b.removeAccount(added.id);
  } catch (e) {
    // Said, not hidden: the owner will find it in their accounts.
    if (!problem.ok) problem.problem.detail += ` ${t("firstRun.problem.leftBehind", { reason: toAppError(e).message })}`;
  }
  return problem;
}

export const connectLocal = (b: StartBackend, p: LocalProbe) => connect(b, { provider: p.provider, display_name: p.provider_name, base_url: p.base_url }, p.provider_name, "look_again");

export const connectKey = (b: StartBackend, service: ProviderDescriptor, key: string) =>
  connect(b, { provider: service.kind, display_name: service.name.replace(/\s*\(.*\)$/, ""), api_key: key.trim() }, service.name, "more_ways");

/** The built-in test provider; an earlier one is used again. */
export async function connectDemo(b: StartBackend, models: readonly StartOption[], name: string): Promise<Outcome<Chosen>> {
  const there = models.find((m) => m.cost === "test_only");
  if (there) return ok({ accountId: there.account_id, modelId: there.model_id });
  return connect(b, { provider: "mock", display_name: name }, name, "retry");
}

/**
 * "Start": create the company and the employee. `plan`: the ChatGPT account whose plan the owner
 * lets employees use with this click; without that the first answer would be refused. When nothing
 * was started after all, that is taken back.
 */
export async function begin(b: StartBackend, request: SimpleStartRequest, plan: string | null = null): Promise<Outcome<SimpleStarted>> {
  let allowed = false;
  try {
    if (plan) {
      await b.allowPlan(plan, true);
      allowed = true;
    }
    return ok(await b.begin(request));
  } catch (e) {
    const err = toAppError(e);
    let detail = err.message;
    if (plan && allowed) {
      try {
        await b.allowPlan(plan, false);
      } catch (undo) {
        detail += ` ${t("firstRun.problem.planLeft", { reason: toAppError(undo).message })}`;
      }
    }
    // Refused before anything was made, usually because the AI went away.
    return no(t("firstRun.problem.begin"), detail, err.code === "invalid" ? "other_ai" : "retry");
  }
}

/**
 * "Connect to <name>": the employee made without an AI answers with this one from now on.
 * `plan` as for `begin`.
 */
export async function attach(b: StartBackend, employeeId: string, ai: StartAi, plan: string | null = null): Promise<Outcome<null>> {
  let allowed = false;
  try {
    if (plan) {
      await b.allowPlan(plan, true);
      allowed = true;
    }
    await b.connect(employeeId, ai);
    return ok(null);
  } catch (e) {
    const err = toAppError(e);
    let detail = err.message;
    if (plan && allowed) {
      try {
        await b.allowPlan(plan, false);
      } catch (undo) {
        detail += ` ${t("firstRun.problem.planLeft", { reason: toAppError(undo).message })}`;
      }
    }
    return no(t("firstRun.problem.attach"), detail, err.code === "invalid" ? "other_ai" : "retry");
  }
}

/** What became of the waiting work once the employee has an AI. */
export type CarriedOn = "continued" | "not_yet" | "nothing";

/** Reasons the newest run stood still that a connected AI can end. */
const FOR_AN_AI: readonly RunReason[] = ["no_model", "model_limit", "model_sign_in", "model_error"];

/**
 * After "Connect to <name>": the work that waited for an AI goes on with "Keep going" where
 * that is offered. `not_yet`: it still waits for something else, which the chat names.
 * `nothing`: no work waited. Never sends a held message: that stays the owner's click.
 */
export async function carryOn(b: { employee: (id: string) => Promise<RunStatusLine | null>; keepGoing: (runId: string) => Promise<unknown> }, employeeId: string): Promise<CarriedOn> {
  let line: RunStatusLine | null;
  try {
    line = await b.employee(employeeId);
  } catch {
    return "not_yet";
  }
  const waited = line !== null && (line.phase === "waiting" || FOR_AN_AI.includes(line.reason)) && line.phase !== "done" && line.phase !== "working";
  if (!line || !waited) return "nothing";
  if (!line.keep_going) return "not_yet";
  try {
    await b.keepGoing(line.run_id);
    return "continued";
  } catch {
    return "not_yet";
  }
}

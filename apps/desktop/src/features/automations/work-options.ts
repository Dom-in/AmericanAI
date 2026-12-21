/** "Only when something changed" and an automation's own AI model: what the form holds and what the row says. */
import type { ModelEntry } from "@/lib/api";
import type { CheckRunView, CheckSource, CheckView, ModelPick, ModelView } from "@/lib/api-automation-checks";
import type { StepRun } from "@/lib/api-automations";
import { formatDateTime, formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { isSelectable, modelKey } from "@/lib/models";

/** Every kind keeps its own text, so looking at another kind loses nothing. */
export interface CheckForm {
  watch: "every" | CheckSource["type"];
  url: string;
  path: string;
  repository: string;
}

export function checkForm(source: CheckSource | null): CheckForm {
  return {
    watch: source?.type ?? "every",
    url: source?.type === "web" ? source.url : "",
    path: source?.type === "path" && source.path !== "." ? source.path : "",
    repository: source?.type === "repository" ? source.repository_id : "",
  };
}

/** `null`: work every time. `undefined`: something is still missing. */
export function sourceOf(form: CheckForm): CheckSource | null | undefined {
  switch (form.watch) {
    case "every":
      return null;
    case "web":
      return /^https?:\/\/[^\s/]/i.test(form.url.trim()) ? { type: "web", url: form.url.trim() } : undefined;
    case "path":
      return { type: "path", path: form.path.trim() || "." };
    case "repository":
      return form.repository ? { type: "repository", repository_id: form.repository } : undefined;
  }
}

export const sameSource = (a: CheckSource | null, b: CheckSource | null) => JSON.stringify(checkForm(a)) === JSON.stringify(checkForm(b));

export const sameModel = (a: ModelPick | null, b: ModelPick | null) => (a && modelKey(a.account_id, a.model_id)) === (b && modelKey(b.account_id, b.model_id));

/** The models that can be chosen, by connection. */
export function modelGroups(models: readonly ModelEntry[]): { id: string; name: string; models: ModelEntry[] }[] {
  const groups = new Map<string, { id: string; name: string; models: ModelEntry[] }>();
  for (const m of models.filter(isSelectable)) {
    const group = groups.get(m.account_id) ?? { id: m.account_id, name: m.account_name, models: [] };
    group.models.push(m);
    groups.set(m.account_id, group);
  }
  return [...groups.values()];
}

/** What is watched, in a few words. */
export function watchedText(check: Pick<CheckView, "source" | "repository">): string {
  switch (check.source.type) {
    case "web":
      return check.source.url;
    case "path":
      return check.source.path === "." ? t("automationCheck.workFolder") : check.source.path;
    case "repository":
      return check.repository ?? t("automationCheck.repoGone");
  }
}

export function resultText(check: CheckRunView): string {
  return check.result === "failed" ? t("automationCheck.failed", { reason: t(`backend.autoCheck.${check.problem ?? "other"}`) }) : t(`automationCheck.${check.result}`);
}

/** `aai_automation::precheck::PRE_CHECK_STEP`. */
export const CHECK_STEP = "@pre_check";

/** The name of a run whose look found nothing to do; null for any other run. */
export function quietText(steps: readonly Pick<StepRun, "step_id" | "output">[]): string | null {
  const look = steps.find((s) => s.step_id === CHECK_STEP)?.output as { found?: boolean; first_look?: boolean } | null | undefined;
  if (look?.found !== false) return null;
  return t(look.first_look ? "automationCheck.first_look" : "automationCheck.nothing_new");
}

export interface Line {
  text: string;
  warn: boolean;
  /** The exact words of a failure, for those who want them. */
  detail?: string;
}

/** What the row says about its checks: what it watches, how the last one went, when a failed one is tried again. */
export function checkLines(check: CheckView): Line[] {
  const lines: Line[] = [{ text: t("automationCheck.watches", { what: watchedText(check) }), warn: false }];
  const last = check.last;
  if (!last) return [...lines, { text: t("automationCheck.notYet"), warn: false }];
  const text = last.checked_at ? t("automationCheck.lastCheck", { result: resultText(last), time: formatRelative(last.checked_at) }) : resultText(last);
  lines.push({ text, warn: last.result === "failed", detail: last.detail ?? undefined });
  if (last.result === "failed" && check.not_before) lines.push({ text: t("automationCheck.tryAgain", { time: formatDateTime(check.not_before) }), warn: false });
  return lines;
}

/** Which model does its work, and why it is another one or none for now. */
export function modelLine(model: ModelView): Line {
  const name = t("automationCheck.modelName", { model: model.model_name, account: model.account_name });
  if (model.state === "ready") return { text: t("automationCheck.usesModel", { model: name }), warn: false };
  const why = t("automationCheck.modelNot", { model: name, reason: t(`automationCheck.state.${model.state}`) });
  if (!model.away_since) return { text: why, warn: true };
  return { text: `${why} ${model.away_model ? t("automationCheck.modelInstead", { model: model.away_model }) : t("automationCheck.modelWaits")}`, warn: true };
}

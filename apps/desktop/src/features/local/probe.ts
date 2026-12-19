/**
 * Pure logic for the Local AI screen's probe column: which models may be
 * probed, the latest result per model, and how a result reads. A probe
 * that got no usable answer is shown as such, never as a failed model.
 */
import type { Tone } from "@/components/ui";
import type { ProbeReport, ProbeRun, ProbeVerdict } from "@/lib/api-model-probe";
import { formatNumber, t } from "@/lib/i18n";

/** The host of `url` is this computer (127.0.0.0/8, ::1 or localhost). */
export function isLoopbackUrl(url: string | null | undefined): boolean {
  if (!url) return false;
  try {
    const u = new URL(url);
    if (u.protocol !== "http:" && u.protocol !== "https:") return false;
    const host = u.hostname.replace(/^\[|\]$/g, "").toLowerCase();
    return host === "localhost" || host === "::1" || /^127(\.\d{1,3}){3}$/.test(host);
  } catch {
    return false;
  }
}

export const probeKey = (accountId: string, modelId: string) => `${accountId}/${modelId}`;

/** The newest report per account and model. */
export function latestByModel(reports: readonly ProbeReport[]): Map<string, ProbeReport> {
  const out = new Map<string, ProbeReport>();
  for (const r of reports) {
    const k = probeKey(r.account_id, r.model_id);
    const have = out.get(k);
    if (!have || have.id < r.id) out.set(k, r);
  }
  return out;
}

export function verdictText(v: ProbeVerdict): string {
  return t(`localProbe.verdict.${v}`);
}

/** Overall tone: a failed tool check is the one that keeps a model out of tool positions. */
export function probeTone(r: ProbeReport): Tone {
  if (r.tools.verdict === "failed") return "danger";
  const all = [r.tools, r.structured_output, r.context.outcome, r.speed.outcome].map((c) => c.verdict);
  if (all.includes("failed")) return "warn";
  if (all.every((v) => v === "passed")) return "ok";
  return "neutral";
}

export function probeHeadline(r: ProbeReport): string {
  if (r.tools.verdict === "failed") return t("localProbe.noTools");
  const tone = probeTone(r);
  if (tone === "ok") return t("localProbe.allPassed");
  if (tone === "warn") return t("localProbe.somePassed");
  return t("localProbe.incomplete");
}

const tokens = (n: number) => formatNumber(n, { maximumFractionDigits: 0 });

export function contextText(r: ProbeReport): string {
  const c = r.context;
  if (c.outcome.verdict === "error") return verdictText("error");
  if (c.failed_at != null) {
    return c.passed_tokens != null
      ? t("localProbe.contextLost", { passed: tokens(c.passed_tokens), failed: tokens(c.failed_at) })
      : t("localProbe.contextNone", { failed: tokens(c.failed_at) });
  }
  return t("localProbe.contextUpTo", { bound: tokens(c.bound) });
}

export function speedText(r: ProbeReport): string {
  const tps = r.speed.tokens_per_sec;
  return tps == null ? t("localProbe.speedUnknown") : t("localProbe.speed", { tps: formatNumber(tps, { maximumFractionDigits: 1 }) });
}

/** The message for a probe the backend refused (a cloud or remote server). */
export function notRunText(run: Extract<ProbeRun, { status: "not_run" }>): string {
  switch (run.refusal.reason) {
    case "cloud_model":
      return t("localProbe.notRunCloud");
    case "not_loopback":
      return t("localProbe.notRunRemote", { url: run.refusal.base_url });
    case "no_base_url":
      return t("localProbe.notRunNoUrl");
  }
}

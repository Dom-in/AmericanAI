/**
 * Pure logic for the Local AI screen's detection column: which `local_detect`
 * finding belongs to which server row, how its state reads, and whether it
 * can be added as an account. Nothing is ever presented as running unless a
 * server answered.
 */
import type { ProviderDescriptor } from "@/lib/api";
import type { LocalFinding } from "@/lib/api-local-detect";
import { plural, t } from "@/lib/i18n";
import type { Tone } from "@/components/ui";

/** The port of a URL, or null when it has none that can be read. */
export function portOf(url: string | null): number | null {
  if (!url) return null;
  try {
    const u = new URL(url);
    if (u.port) return Number(u.port);
    return u.protocol === "https:" ? 443 : u.protocol === "http:" ? 80 : null;
  } catch {
    return null;
  }
}

/**
 * Findings for one server row: those identified as this kind; otherwise an
 * unidentified answer on this server's default port is not shown here (it
 * goes to "Other servers"), but "not running" / "not responding" on that port is.
 */
export function findingsFor(d: Pick<ProviderDescriptor, "kind" | "default_base_url">, findings: readonly LocalFinding[]): LocalFinding[] {
  const own = findings.filter((f) => f.provider === d.kind);
  if (own.length > 0) return own;
  const port = portOf(d.default_base_url);
  return findings.filter((f) => f.provider === null && f.port === port);
}

/** Findings that answered but belong to no listed local server (for example an unidentified OpenAI-compatible server). */
export function otherFindings(servers: readonly Pick<ProviderDescriptor, "kind">[], findings: readonly LocalFinding[]): LocalFinding[] {
  const kinds = new Set(servers.map((s) => s.kind));
  return findings.filter((f) => f.provider !== null && !kinds.has(f.provider));
}

/** Something answered on the port (not "not running" or "not responding"). */
export const answered = (f: LocalFinding) => f.state.state !== "not_running" && f.state.state !== "not_responding" && f.state.state !== "not_a_model_server";

/** Can be added as an account right here: a usable kind, no key needed, not already added. */
export function canAdd(f: LocalFinding, addedUrls: ReadonlySet<string> = new Set()): boolean {
  return f.provider !== null && answered(f) && f.state.state !== "needs_key" && f.existing_account_ids.length === 0 && !addedUrls.has(f.base_url);
}

export function findingTone(f: LocalFinding): Tone {
  switch (f.state.state) {
    case "found":
      return f.state.tentative ? "warn" : "ok";
    case "loading":
    case "needs_key":
    case "open_ai_compatible":
    case "unknown":
      return "warn";
    default:
      return "neutral";
  }
}

/** One line for the finding's state. */
export function findingText(f: LocalFinding): string {
  const count = f.models.length;
  switch (f.state.state) {
    case "found":
      return f.state.tentative ? plural("local.answeringTentative", count) : plural("local.answering", count);
    case "loading":
      return t("local.loadingModel");
    case "needs_key":
      return t("local.needsKey");
    case "open_ai_compatible":
      return plural("local.openAiCompatible", count);
    case "unknown":
      return t("local.unidentified");
    case "not_responding":
      return t("local.notResponding");
    case "not_running":
      return t("local.notRunning");
    case "not_a_model_server":
      return t("local.notDetected");
  }
}

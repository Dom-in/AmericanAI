import type { Tone } from "@/components/ui";
import type { ConnectionStatus, ExtAgentView } from "@/lib/api-ext-agents";
import { t } from "@/lib/i18n";

/** The sign-in state in plain words, with the backend's reason where it gave one. */
export function connectionText(c: ConnectionStatus): { tone: Tone; label: string; detail: string | null } {
  switch (c.state) {
    case "signed_in":
      return { tone: "ok", label: t("externalAgents.signedIn"), detail: null };
    case "not_signed_in":
      return { tone: "warn", label: t("externalAgents.notSignedIn"), detail: null };
    case "key_set":
      return { tone: "ok", label: t("externalAgents.keySet"), detail: null };
    case "key_not_set":
      return { tone: "warn", label: t("externalAgents.keyNotSet"), detail: null };
    case "cli_missing":
      return { tone: "neutral", label: t("externalAgents.cliMissing"), detail: t("externalAgents.lookedFor", { where: c.looked_for }) };
    case "not_allowed_by_vendor_terms":
      return { tone: "danger", label: t("externalAgents.notAllowed"), detail: c.reason };
    case "unclear_ask_vendor":
      return { tone: "warn", label: t("externalAgents.unclear"), detail: c.reason };
    case "visible_terminal_only":
      return { tone: "neutral", label: t("externalAgents.terminalOnly"), detail: null };
    case "unknown":
      return { tone: "neutral", label: t("externalAgents.unknown"), detail: c.reason };
  }
}

/**
 * The built-in apps by their stable key (aai-extagent `presets::KEYS`): the app's own name, and
 * how it is paid for, in the owner's language. The backend's English name is only the fallback.
 */
const PRESETS: Record<string, (() => string) | undefined> = {
  "claude-code": () => t("externalAgents.ownPlanApp", { app: "Claude Code" }),
  "claude-code-key": () => t("externalAgents.apiKeyApp", { app: "Claude Code" }),
  "gemini-cli": () => t("externalAgents.apiKeyApp", { app: "Gemini CLI" }),
  antigravity: () => t("externalAgents.googleAccountApp", { app: "Antigravity" }),
  freebuff: () => t("externalAgents.terminalApp", { app: "Freebuff" }),
  "mistral-vibe": () => t("externalAgents.apiKeyApp", { app: "Mistral Vibe" }),
  "muse-code": () => t("externalAgents.apiKeyApp", { app: "Muse Code" }),
  "copilot-cli": () => t("externalAgents.copilotAccountApp", { app: "GitHub Copilot CLI" }),
};

/**
 * An app's name as the owner reads it. A built-in app (`preset`, from the backend) is named in the
 * owner's language; any other name is the owner's own, or the backend's English as a fallback.
 */
export function appName(displayName: string, preset?: string | null): string {
  const named = preset ? PRESETS[preset] : undefined;
  if (named) return named();
  const own = displayName.match(/^(.+) \(your subscription\)$/)?.[1];
  if (own) return t("externalAgents.ownPlanApp", { app: own });
  const key = displayName.match(/^(.+) \(API key\)$/)?.[1];
  return key ? t("externalAgents.apiKeyApp", { app: key }) : displayName;
}

/** Sign-in is offered only for the vendor's own login, where the terms allow it and the CLI is there. A further account signs in under Connect an AI. */
export function canSignIn(a: ExtAgentView): boolean {
  return !a.spec.account_of && a.spec.auth.mode === "vendor_login" && a.spec.auth.vendor_login.status === "allowed" && a.detection.installed && a.spec.auth.login !== null;
}

/**
 * The agents an employee can be staffed on: those added and enabled. The current choice stays
 * listed even when it was disabled or removed since, so the select shows the truth.
 */
export function staffingOptions(agents: ExtAgentView[], current: string, forBoss = false): { id: string; label: string }[] {
  const out = agents.filter((a) => a.saved && a.enabled).map((a) => ({ id: a.spec.id, label: appName(a.spec.display_name, a.preset) }));
  // For the boss, Claude Code leads: it is the app the boss works in best.
  if (forBoss) out.sort((a, b) => Number(isClaudeCode(b.id)) - Number(isClaudeCode(a.id)));
  if (current !== "" && !out.some((o) => o.id === current)) {
    const known = agents.find((a) => a.spec.id === current);
    out.push({ id: current, label: t("externalAgents.notEnabled", { name: known ? appName(known.spec.display_name, known.preset) : current }) });
  }
  return out;
}

function isClaudeCode(id: string): boolean {
  return id === "claude-code" || id.startsWith("claude-code-");
}

/**
 * What to say where an employee is shown, when they work through an agent app
 * on the owner's own account and plan; null otherwise.
 */
export function ownersAppText(agents: readonly ExtAgentView[] | undefined, staffedOn: string | null | undefined, name: string): string | null {
  const agent = staffedOn ? agents?.find((a) => a.spec.id === staffedOn) : undefined;
  if (!agent?.owners_sign_in) return null;
  return t("externalAgents.onOwnersAccount", { name, app: appName(agent.spec.display_name, agent.preset) });
}

/** Adding it saves its key in the app's environment: the owner must first accept what that exposes. */
export function needsKeyAcknowledgement(a: Pick<ExtAgentView, "spec">): boolean {
  return a.spec.auth.mode === "api_key" && a.spec.api_key_exposure_acknowledged !== true;
}

/**
 * The spec to save when the owner presses Add. The acknowledgement is sent only when the owner
 * ticked it; the backend refuses API-key mode without it, and accepts it from the owner only.
 */
export function specToAdd(a: Pick<ExtAgentView, "spec">, acknowledged: boolean): ExtAgentView["spec"] {
  return needsKeyAcknowledgement(a) && acknowledged ? { ...a.spec, api_key_exposure_acknowledged: true } : a.spec;
}

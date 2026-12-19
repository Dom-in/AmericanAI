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

/** Sign-in is offered only for the vendor's own login, where the terms allow it and the CLI is there. */
export function canSignIn(a: ExtAgentView): boolean {
  return a.spec.auth.mode === "vendor_login" && a.spec.auth.vendor_login.status === "allowed" && a.detection.installed && a.spec.auth.login !== null;
}

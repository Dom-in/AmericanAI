/** Plain-language state of a connected account. No JSX; unit tested in `accounts.test.ts`. */
import type { Tone } from "@/components/ui";
import { isLoopbackUrl } from "@/features/local/probe";
import { PAIRED_DEVICE, type FailureKind, type ProviderAccount, type ProviderDescriptor } from "@/lib/api";

export type AccountState = "ready" | "trouble" | "down" | "unchecked" | "off" | "needsKey";

const TONE: Record<AccountState, Tone> = { ready: "ok", trouble: "warn", down: "danger", unchecked: "neutral", off: "neutral", needsKey: "warn" };

/** A missing key comes before the recorded health: nothing can work without it. "Off" comes first: the owner chose it. */
export function accountState(account: Pick<ProviderAccount, "enabled" | "health" | "has_secret">, provider: Pick<ProviderDescriptor, "requires_api_key">): AccountState {
  if (!account.enabled) return "off";
  if (provider.requires_api_key && !account.has_secret) return "needsKey";
  switch (account.health.status) {
    case "healthy":
      return "ready";
    case "degraded":
      return "trouble";
    case "unavailable":
      return "down";
    case "unknown":
      return "unchecked";
  }
}

export const stateTone = (state: AccountState): Tone => TONE[state];

/**
 * What the row offers without opening Details: the one step that moves this account forward.
 * A service that refused the key will refuse it again, so that asks for a key and not for a test.
 */
export function nextStep(state: AccountState, lastError: FailureKind | null): "test" | "edit" | null {
  if (state === "needsKey") return "edit";
  if ((state === "trouble" || state === "down") && (lastError === "auth" || lastError === "missing_credential")) return "edit";
  return state === "ready" || state === "off" ? null : "test";
}

/**
 * Where the AI runs, which also decides who bills for it. A server at this
 * computer's own address (such as a custom one at 127.0.0.1) is on this PC, not online.
 */
export function placeOf(provider: Pick<ProviderDescriptor, "kind" | "local">, endpoint?: string | null): "practice" | "thisPc" | "otherPc" | "online" {
  if (provider.kind === "mock") return "practice";
  if (provider.kind === PAIRED_DEVICE) return "otherPc";
  return provider.local || isLoopbackUrl(endpoint) ? "thisPc" : "online";
}

/** App lock logic without JSX: idle detection and wording. Tested in `session.test.ts`. */
import type { SessionState } from "./api-session";
import { t } from "@/lib/i18n";

/** Minimum passphrase length (aai-security `NewCredential::validate`). */
export const MIN_PASSPHRASE_CHARS = 8;

/** Whether the app lock applies: a passphrase is set and someone is signed in. */
export function idleLockApplies(state: SessionState | undefined): boolean {
  return !!state && state.mode === "locked" && !state.locked && state.idle_timeout_secs > 0;
}

/** True when no input arrived for the idle timeout. */
export function idleExpired(lastInputMs: number, nowMs: number, idleTimeoutSecs: number): boolean {
  return idleTimeoutSecs > 0 && nowMs - lastInputMs >= idleTimeoutSecs * 1000;
}

/** "30 minutes", "1 hour", "90 seconds". */
export function describeIdle(secs: number): string {
  if (secs % 3600 === 0) return t("lib.hours", { count: secs / 3600 });
  if (secs % 60 === 0) return t("lib.minutes", { count: secs / 60 });
  return t("lib.seconds", { count: secs });
}

/** Why a new passphrase cannot be used, or null. Mirrors the backend's minimum rules. */
export function newPassphraseProblem(passphrase: string, repeat: string): string | null {
  if ([...passphrase].length < MIN_PASSPHRASE_CHARS) return t("lib.passphraseTooShort", { n: MIN_PASSPHRASE_CHARS });
  if ([...new Set(passphrase)].length === 1) return t("lib.passphraseRepeated");
  if (passphrase !== repeat) return t("lib.passphraseDiffer");
  return null;
}

/** Whether a failed action asks for the passphrase again (aai-security `RequiresReauth`). */
export function needsReauthentication(message: string): boolean {
  return message.includes("re-authentication required");
}

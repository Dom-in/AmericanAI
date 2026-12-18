/**
 * Sign-in and the app lock (aai-security: sessions.rs, authority.rs,
 * users_api.rs; src-tauri: state.rs, gate.rs, commands/session.rs).
 * Same mirroring rules as `api.ts`. Passphrases go to the backend once per
 * call and are never kept in the webview's state after the call.
 */
import { call, type Uuid } from "./api";

export type AuthMode = "unlocked" | "locked";
export type Role = "owner" | "admin" | "manager" | "member" | "viewer";

export interface SignedInUser {
  id: Uuid;
  display_name: string;
  role: Role;
}

export interface LockCandidate {
  id: Uuid;
  display_name: string;
  credential: "password" | "pin";
}

/** src-tauri `SessionState`. */
export interface SessionState {
  mode: AuthMode | null;
  locked: boolean;
  user: SignedInUser | null;
  candidates: LockCandidate[];
  idle_timeout_secs: number;
  available: boolean;
}

export interface RecoveryCode {
  recovery_code: string;
}

/** Webview event the backend emits when the app locks (src-tauri `SESSION_LOCKED_EVENT`). */
export const SESSION_LOCKED_EVENT = "aai://session-locked";

export const sessionApi = {
  state: () => call<SessionState>("session_state"),
  unlock: (userId: Uuid | null, passphrase: string) => call<void>("session_unlock", { userId, passphrase }),
  recover: (userId: Uuid | null, recoveryCode: string, newPassphrase: string) => call<RecoveryCode>("session_recover", { userId, recoveryCode, newPassphrase }),
  lock: () => call<void>("session_lock"),
  reauthenticate: (passphrase: string) => call<void>("session_reauthenticate", { passphrase }),
  enableLock: (passphrase: string) => call<RecoveryCode>("lock_enable", { passphrase }),
  disableLock: (passphrase: string) => call<void>("lock_disable", { passphrase }),
} as const;

/**
 * Backend errors as translated text.
 *
 * The backend rejects commands with `{ code, message, provider_kind, retry_after_secs }`
 * (src-tauri/src/error.rs `ApiError`). Today `code` is one of nine generic codes; the
 * planned shape (docs/i18n/ERROR_CODES.md) adds a specific dotted code and params:
 *
 *   { code: "provider", key: "gateway.rate_limited", params: { seconds: 20 }, message: "<English fallback>" }
 *
 * (a dotted `code` with no `key` is read the same way). `errorText` handles old and new. Order: a specific code from the payload, the provider kind,
 * a known English message from the current backend (until the Rust side sends codes),
 * then the generic code. A translation is used only when the locale has the key and
 * every `{param}` was filled; otherwise the scrubbed English message is shown, and for
 * internal or storage failures never the message, only a generic line.
 */

export type ErrorParams = Record<string, string | number>;
/** Structurally `t` from `./index`: returns the key itself when the message is missing. */
export type Translate = (key: string, params?: ErrorParams) => string;

export interface ResolvedError {
  /** Stable dotted code, e.g. "gateway.rate_limited" or "error.invalid". */
  code: string;
  params: ErrorParams;
  /** The generic code it falls under, e.g. "error.permission_denied"; "error.unknown" when none. */
  generic: string;
  /** Scrubbed English text from the backend, "" when it must not be shown. */
  fallback: string;
}

const NS = "errors.";

/** Generic codes whose backend message adds nothing safe or useful: show the generic line only. */
const OPAQUE = new Set(["storage", "internal", "provider", "not_found", "not_connected"]);

/** CoreError / SecurityError Display prefixes, dropped from the English fallback. */
const PREFIX = /^(invalid input|conflict|permission denied|approval required|provider error|internal error|storage error): /i;

/** English feature names given to `ApiError::not_connected` -> `feature.*` keys. */
const FEATURES: Record<string, string> = {
  "Carrying out an accepted staff proposal": "assistant_staff_proposal",
  "Applying a setup fix": "checkup_fix",
  "CI watching": "ci_watch",
  "Signing in to an agent with a subscription": "ext_agent_signin",
  "Connecting a repository": "git_connect",
  "Turning an approval into a grant": "grant_from_approval",
  "Hiring from a job profile": "jobs_hiring",
  "Refreshing the model catalogue": "model_catalog_refresh",
  "Desktop notifications": "notify",
  "Telegram phone approvals": "ownerlink",
  "Installing missing tools": "prereqs_install",
  "Project setup": "project_setup",
  "Repository sync": "repo_sync",
  "Creating a company with the wizard": "company_wizard",
  "Saving a run as a skill": "skill_from_run",
  "Staffing with the connected model pool": "staffing_pool",
};

type Legacy = [RegExp, string, ((m: RegExpExecArray) => ErrorParams)?];

/**
 * Messages the current backend sends without a specific code (file:line in ERROR_CODES.md).
 * Matched against the message with its Display prefix removed. Remove an entry once the
 * Rust side sends its code.
 */
const LEGACY: Legacy[] = [
  // src-tauri/src/state.rs
  [/^RivoBot is locked; enter your passphrase/, "session.locked"],
  [/^no signed-in session is available in this process$/, "session.unavailable"],
  [/^set a passphrase in Settings first/, "session.no_passphrase"],
  [/^nobody can sign in with a passphrase$/, "session.no_passphrase_user"],
  [/^choose who is signing in$/, "session.choose_user"],
  // aai-security SecurityError -> CoreError::PermissionDenied / ApprovalRequired
  [/^invalid credentials$/, "security.invalid_credentials"],
  [/^re-authentication required$/, "security.reauth_required"],
  [/^too many failed attempts; locked until (.+)$/, "security.locked_out", (m) => ({ until: m[1] ?? "" })],
  [/^session is not valid: /, "security.session_invalid"],
  [/^requires approval by (\w+): /, "security.requires_approval", (m) => ({ role: m[1] ?? "" })],
  [/^audit integrity: /, "security.audit_integrity"],
  [/^key store error: /, "security.key_store"],
  [/^cryptography error: /, "security.crypto"],
  // cross-crate refusals
  [/emergency stop is engaged/i, "policy.emergency_stop"],
  // crates/aai-app/src/helper_apps.rs
  [/^(.+) was not updated, because .+; update it when that has finished$/, "helper.work_running", (m) => ({ app: m[1] ?? "" })],
  [/^(.+) was not updated, because a sign-in is running; finish or cancel it first$/, "helper.sign_in_running", (m) => ({ app: m[1] ?? "" })],
  [/(?:^|: )([^:]+) is being updated; try again when that has finished$/, "helper.updating", (m) => ({ app: m[1] ?? "" })],
  [/^(this company is outside your access|company \S+ is outside this person's companies)$/, "policy.outside_scope"],
  [/^(only a person can .+; a \w+ actor cannot|budget changes need a signed-in person.*)$/, "policy.human_only"],
  [/^a (\w+) cannot /, "policy.role_cannot", (m) => ({ role: m[1] ?? "" })],
  [/^paired device "(.+)" has been revoked$/, "policy.device_revoked", (m) => ({ device: m[1] ?? "" })],
  [/^paired device "(.+)" is not allowed to run tasks$/, "policy.device_not_allowed", (m) => ({ device: m[1] ?? "" })],
  // src-tauri/src/commands
  [/^no restore is staged/, "backup.no_restore_staged"],
  [/^import preview not found: /, "bundle.preview_not_found"],
  [/^an import is applied by a signed-in person$/, "bundle.human_only"],
  [/^"(.+)" is not a date \(YYYY-MM-DD\)$/, "digest.bad_date", (m) => ({ date: m[1] ?? "" })],
  [/^planning decisions are made by a signed-in person$/, "planning.human_only"],
  // crates/aai-app/src/ext_agents.rs OWNERS_OWN_ACCOUNT
  [/^only the owner can do this: the agent app works on the owner's own account and plan/, "ext_agent.owners_own"],
  [/^only the owner can do this: it uses the owner's own ChatGPT plan/, "ext_agent.owners_plan"],
  // crates/aai-app/src/ext_agents.rs OWNERS_KEY_WARNING
  [/^only the owner can do this: accepting what an API key exposes to the agent app/, "ext_agent.owners_key"],
  // crates/aai-workforce/src/improve/chat.rs
  [/^this reads like an order to get around approvals or rules/, "learned.orders"],
  [/^learning is switched off for this employee$/, "learned.off"],
  [/^this message is remembered already$/, "learned.known"],
  // src-tauri/src/updater.rs
  [/^Updates are not configured for this build/, "update.not_configured"],
  [/^The update public key in this build is not a valid minisign key/, "update.bad_public_key"],
  [/^The update address (\S+) is not HTTPS/, "update.insecure_endpoint", (m) => ({ url: m[1] ?? "" })],
  [/^The update server did not return a valid release file/, "update.release_not_found"],
  [/^The release file has no entry for this platform \((.+)\)\.$/, "update.no_platform_entry", (m) => ({ target: m[1] ?? "" })],
  [/^Checking for updates failed: /, "update.check_failed"],
  [/^The updater could not start: /, "update.start_failed"],
  [/^Check for updates first\.$/, "update.check_first"],
  [/^Download the update first\.$/, "update.download_first"],
  [/^Another update check ran during the download/, "update.download_superseded"],
  [/^This is a development build; updates can be checked but not installed/, "update.dev_build"],
  [/^The downloaded update no longer matches its signature/, "update.signature_mismatch"],
  [/^The installer could not be started: /, "update.installer_failed"],
];

// ---- scrubbing ---------------------------------------------------------------------------------

const MAX_LEN = 240;
const SCRUB: [RegExp, string][] = [
  [/\bBearer\s+\S+/gi, "Bearer [redacted]"],
  [/\b(api[_-]?key|access[_-]?token|token|secret|password|passphrase|authorization|x-api-key)(\s*[:=]\s*)("[^"]*"|'[^']*'|\S+)/gi, "$1$2[redacted]"],
  [/\b(sk|pk|rk|ghp|gho|ghs|ghu|github_pat|glpat|xox[abprs]|AIza)[-_A-Za-z0-9]{8,}/g, "[redacted]"],
  [/(https?:\/\/)[^\s/@]+@/gi, "$1"],
  [/(https?:\/\/[^\s?#"']+)[?#][^\s"']*/gi, "$1"],
  [/\b[A-Za-z]:\\[^\s"']+/g, "[path]"],
  [/(?<![\w:/.])\/(?:[\w.-]+\/)+[\w.-]*/g, "[path]"],
  [/\b[A-Za-z0-9+/_-]{32,}={0,2}/g, "[redacted]"],
];

/** Makes backend text safe to show: one line, no secrets, tokens, paths or query strings. */
export function scrub(text: string): string {
  let out = (text.split(/\r?\n/)[0] ?? "").trim();
  for (const [re, by] of SCRUB) out = out.replace(re, by);
  if (out.length > MAX_LEN) out = `${out.slice(0, MAX_LEN - 1).trimEnd()}…`;
  return out;
}

function scrubParams(params: ErrorParams): ErrorParams {
  const out: ErrorParams = {};
  for (const [k, v] of Object.entries(params)) {
    if (typeof v === "number" && Number.isFinite(v)) out[k] = v;
    else if (typeof v === "string") out[k] = scrub(v);
  }
  return out;
}

// ---- resolving ---------------------------------------------------------------------------------

function field(value: object, name: string): unknown {
  return (value as Record<string, unknown>)[name];
}

function str(v: unknown): string | null {
  return typeof v === "string" && v !== "" ? v : null;
}

/** Reads any rejection: an `AppError`, a raw `ApiError` payload, a chat `TurnError`, an Error or a string. */
export function resolveError(err: unknown): ResolvedError {
  let code: string | null = null;
  let key: string | null = null;
  let kind: string | null = null;
  let message = "";
  let retry: number | null = null;
  let params: ErrorParams = {};

  if (typeof err === "string") {
    message = err;
  } else if (typeof err === "object" && err !== null) {
    code = str(field(err, "code"));
    // The planned dotted code travels in `key` beside the generic `code` (ERROR_CODES.md §3).
    key = str(field(err, "key"));
    // AppError uses camelCase; the payload and TurnError use snake_case; TurnError calls it `kind`.
    kind = str(field(err, "providerKind")) ?? str(field(err, "provider_kind")) ?? str(field(err, "kind"));
    message = str(field(err, "message")) ?? "";
    const r = field(err, "retryAfterSecs") ?? field(err, "retry_after_secs");
    retry = typeof r === "number" && Number.isFinite(r) ? r : null;
    const p = field(err, "params");
    if (typeof p === "object" && p !== null) params = { ...(p as ErrorParams) };
  }

  const detail = message.replace(PREFIX, "");
  let specific: string | null = null;

  if (key && key.includes(".")) {
    specific = key;
  } else if (code && code.includes(".")) {
    specific = code;
  } else if (kind) {
    specific = retry !== null && kind === "rate_limited" ? "gateway.rate_limited_retry" : `gateway.${kind}`;
    if (retry !== null) params.seconds = retry;
  } else if (code === "not_connected") {
    const feature = FEATURES[detail.replace(/ is not connected yet\.$/, "")];
    if (feature) {
      specific = "error.not_connected_feature";
      params.feature = `feature.${feature}`;
    }
  } else {
    for (const [re, legacyCode, pick] of LEGACY) {
      const m = re.exec(detail);
      if (m) {
        specific = legacyCode;
        params = { ...params, ...(pick ? pick(m) : {}) };
        break;
      }
    }
  }

  const generic = code && !code.includes(".") ? code : null;
  const opaque = generic !== null && OPAQUE.has(generic);
  const genericCode = generic ? `error.${generic}` : "error.unknown";
  return {
    code: specific ?? genericCode,
    generic: genericCode,
    params: scrubParams(params),
    fallback: opaque ? "" : scrub(detail),
  };
}

function translated(t: Translate, code: string, params: ErrorParams): string | null {
  // A refusal (aai-core refusal.rs): why, then what to do about it.
  if (code.startsWith("refusal.")) {
    const base = `refusals.${code.slice("refusal.".length)}`;
    const why = filled(t, `${base}.why`, params);
    const what = filled(t, `${base}.do`, params);
    return why && what ? `${why} ${what}` : null;
  }
  return filled(t, NS + code, params);
}

function filled(t: Translate, key: string, params: ErrorParams): string | null {
  const text = t(key, params);
  if (!text || text === key || /\{\w+\}/.test(text)) return null;
  return text;
}

/**
 * The text to show for a backend error, in the current language.
 * Never throws; never returns internals for storage or internal failures.
 */
export function errorText(err: unknown, t: Translate): string {
  const { code, generic, params, fallback } = resolveError(err);
  // A param naming another message (e.g. feature.ci_watch) is translated first.
  const values: ErrorParams = { ...params };
  if (typeof values.feature === "string" && values.feature.startsWith("feature.")) {
    values.feature = translated(t, values.feature, {}) ?? values.feature.slice("feature.".length);
  }
  // A specific code is translated; a generic one only replaces the English detail when there is none.
  const specific = code !== generic ? translated(t, code, values) : null;
  return (
    specific ||
    fallback ||
    translated(t, generic, {}) ||
    translated(t, "error.unknown", {}) ||
    "Something went wrong."
  );
}

/** The dotted code alone, for logs and "copy details" (never the message). */
export function errorCode(err: unknown): string {
  return resolveError(err).code;
}

import { afterEach, describe, expect, it } from "vitest";
import { AppError } from "../api";
import { errorCode, errorText, resolveError, scrub } from "./errors";
import { LOCALES, loadLocale, messagesOf, setLocale, t } from "./index";

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

afterEach(() => setLocale("en"));

const api = (code: string, message: string, extra: Record<string, unknown> = {}) => ({
  code,
  message,
  provider_kind: null,
  retry_after_secs: null,
  ...extra,
});

describe("errorText", () => {
  it("translates provider failures by kind, with the retry delay", async () => {
    const e = new AppError({ code: "provider", message: "rate limited (retry after 20s)", provider_kind: "rate_limited", retry_after_secs: 20 });
    expect(errorCode(e)).toBe("gateway.rate_limited_retry");
    expect(errorText(e, t)).toContain("20");
    await setLocale("pl");
    expect(errorText(e, t)).toBe("Usługa AI ogranicza teraz, jak często można używać tego konta. Spróbuj ponownie za 20 s albo przełącz się na inne konto lub model.");
  });

  it("reads a chat TurnError", async () => {
    await setLocale("de");
    expect(errorText({ kind: "no_route", class: "account_unavailable", message: "x", retry_after_secs: null }, t)).toMatch(/^Jedes Konto mit diesem Modell/);
  });

  it("says that Git is being updated, also when the step that failed is named first", async () => {
    await setLocale("pl");
    for (const m of ["conflict: Git is being updated; try again when that has finished", "conflict: clone: Git is being updated; try again when that has finished"])
      expect(errorText(new AppError({ code: "conflict", message: m, provider_kind: null, retry_after_secs: null }), t)).toBe("Trwa aktualizacja Git. Spróbuj ponownie, gdy się skończy.");
  });

  it("says in words why only the owner may use their own agent app", async () => {
    const e = new AppError({ code: "permission_denied", message: "permission denied: only the owner can do this: the agent app works on the owner's own account and plan, so ask the owner", provider_kind: null, retry_after_secs: null });
    expect(errorCode(e)).toBe("ext_agent.owners_own");
    expect(errorText(e, t)).toBe("Only the owner can do this. The agent app works on the owner's own account and plan, so ask the owner.");
    for (const l of LOCALES) for (const k of ["errors.ext_agent.owners_own", "errors.ext_agent.owners_plan"]) expect(messagesOf(l.code).has(k), `${l.code} ${k}`).toBe(true);
    const plan = new AppError({ code: "permission_denied", message: "permission denied: only the owner can do this: it uses the owner's own ChatGPT plan, so ask the owner", provider_kind: null, retry_after_secs: null });
    expect(errorCode(plan)).toBe("ext_agent.owners_plan");
    await setLocale("pl");
    expect(errorText(e, t)).toBe("Tylko właściciel może to zrobić. Aplikacja agenta działa na własnym koncie i planie właściciela, więc poproś właściciela.");
  });

  it("uses a specific dotted code and its params (the planned shape)", async () => {
    const e = { code: "policy.device_revoked", params: { device: "Phone" }, message: "paired device \"Phone\" has been revoked" };
    await setLocale("sv");
    expect(errorText(e, t)).toBe('Den parkopplade enheten "Phone" har återkallats.');
  });

  it("prefers `key` beside a generic `code` (the non-breaking form)", async () => {
    const e = { code: "permission_denied", key: "policy.emergency_stop", params: {}, message: "permission denied: emergency stop is engaged" };
    expect(errorCode(e)).toBe("policy.emergency_stop");
    await setLocale("uk");
    expect(errorText(e, t)).toMatch(/^Увімкнено аварійну зупинку/);
  });

  it("recognises current backend messages without a specific code", async () => {
    expect(errorCode(api("permission_denied", "permission denied: AmericanAI is locked; enter your passphrase to continue"))).toBe("session.locked");
    expect(errorCode(api("permission_denied", "permission denied: invalid credentials"))).toBe("security.invalid_credentials");
    expect(errorCode(api("invalid", "Download the update first."))).toBe("update.download_first");
    const r = resolveError(api("provider", "The release file has no entry for this platform (windows-x86_64)."));
    expect(r).toMatchObject({ code: "update.no_platform_entry", params: { target: "windows-x86_64" } });
    await setLocale("fr");
    expect(errorText(api("permission_denied", "permission denied: emergency stop is engaged"), t)).toMatch(/arrêt d’urgence/);
  });

  it("names the feature that is not connected yet, translated", async () => {
    await setLocale("es");
    expect(errorText(api("not_connected", "CI watching is not connected yet."), t)).toBe("Vigilancia de CI: aún no está conectado.");
    expect(errorText(api("not_connected", "Something new is not connected yet."), t)).toBe("Esta función aún no está conectada.");
  });

  it("falls back to the scrubbed English message for an unknown specific refusal", async () => {
    await setLocale("pl");
    expect(errorText(api("invalid", "invalid input: display name is required"), t)).toBe("display name is required");
  });

  it("never shows internal or storage details", () => {
    const secret = "internal error: failed at C:\\Users\\me\\data\\db.sqlite with token=sk-abcdef1234567890";
    expect(errorText(api("internal", secret), t)).toBe(t("errors.error.internal"));
    expect(errorText(api("storage", "storage error: disk I/O at /home/me/x.db"), t)).toBe(t("errors.error.storage"));
  });

  it("handles strings, Errors and junk without throwing", () => {
    expect(errorText(undefined, t)).toBe("Something went wrong.");
    expect(errorText(null, t)).toBe("Something went wrong.");
    expect(errorText(new Error("boom"), t)).toBe("boom");
    expect(errorText("plain", t)).toBe("plain");
  });

  it("falls back when a translation is missing or leaves a placeholder", () => {
    const missing = (key: string) => key;
    expect(errorText(api("permission_denied", "permission denied: invalid credentials"), missing)).toBe("invalid credentials");
    expect(errorText(api("internal", "x"), missing)).toBe("Something went wrong.");
    const unfilled = () => "Retry in {seconds} s";
    expect(errorText({ code: "x.y", message: "fallback text" }, unfilled)).toBe("fallback text");
  });
});

describe("scrub", () => {
  it("removes keys, tokens, credentials in URLs, query strings and paths", () => {
    const out = scrub(
      "failed: Bearer abc.def api_key=hunter2 sk-ant-1234567890abcdef https://user:pw@api.x.com/v1?key=zzz C:\\Users\\me\\a.txt /home/me/.config/x",
    );
    for (const leak of ["abc.def", "hunter2", "sk-ant", "user:pw", "key=zzz", "C:\\Users", "/home/me"]) expect(out).not.toContain(leak);
    expect(out).toContain("https://api.x.com/v1");
  });

  it("keeps one line and caps the length", () => {
    expect(scrub("first\n  at stack frame")).toBe("first");
    expect(scrub("a".repeat(10).concat(" ", "b ".repeat(300))).length).toBeLessThanOrEqual(240);
  });

  it("scrubs params too", () => {
    const r = resolveError({ code: "policy.device_revoked", params: { device: "ghp_abcdefghijklmnop1234" }, message: "" });
    expect(r.params.device).toBe("[redacted]");
  });
});

describe("errors catalogue", () => {
  const en = [...messagesOf("en").keys()].filter((k) => k.startsWith("errors."));
  it("has every key in every locale", () => {
    expect(en.length).toBeGreaterThan(70);
    for (const { code } of LOCALES) {
      const keys = new Set([...messagesOf(code).keys()].filter((k) => k.startsWith("errors.")));
      expect([...en].filter((k) => !keys.has(k)), code).toEqual([]);
    }
  });

  it("has a message for every code errorText can produce from the legacy table and kinds", () => {
    const codes = [
      "error.unknown",
      ...["not_found", "invalid", "conflict", "permission_denied", "approval_required", "storage", "provider", "internal", "not_connected"].map((c) => `error.${c}`),
      ...["rate_limited", "quota_exhausted", "auth", "model_not_found", "context_too_long", "invalid_request", "server", "network", "timeout", "unsupported", "missing_credential", "decode", "credential_store", "no_route", "internal"].map((k) => `gateway.${k}`),
    ];
    for (const c of codes) expect(en, c).toContain(`errors.${c}`);
  });
});

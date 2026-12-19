import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { AppError, toAppError } from "./api";
import { companySettingsApi } from "./api-company-settings";
import { errorText } from "./i18n/errors";

describe("company safety settings and keyed errors", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  it("sends the argument names the Rust command takes", async () => {
    await companySettingsApi.safety("c1");
    expect(invoke).toHaveBeenLastCalledWith("company_safety_settings_get", { companyId: "c1" });
  });

  it("keeps the backend's translation key and params on the error", () => {
    const e = toAppError({ code: "provider", message: "rate limited", provider_kind: "rate_limited", retry_after_secs: 20, key: "gateway.rate_limited_retry", params: { seconds: 20 } });
    expect(e).toBeInstanceOf(AppError);
    expect(e.key).toBe("gateway.rate_limited_retry");
    expect(e.params).toEqual({ seconds: 20 });
    const plain = toAppError({ code: "invalid", message: "bad" });
    expect(plain.key).toBeNull();
    expect(plain.params).toEqual({});
  });

  it("shows the translated text for a keyed error", () => {
    const e = toAppError({ code: "invalid", message: "Check for updates first.", provider_kind: null, retry_after_secs: null, key: "update.check_first" });
    const t = (key: string) => (key === "errors.update.check_first" ? "Translated" : key);
    expect(errorText(e, t)).toBe("Translated");
  });
});

import { afterEach, describe, expect, it } from "vitest";
import { LOCALES, getLocale, setLocale } from "@/lib/i18n";
import { APP_LOCALES, appLocaleAdapter, switchAppLocale } from "./locale";

afterEach(() => setLocale("en"));

describe("first-run language adapter", () => {
  it("offers every app language by native name", () => {
    expect(APP_LOCALES.map((l) => l.code)).toEqual(LOCALES.map((l) => l.code));
    expect(APP_LOCALES.find((l) => l.code === "pl")?.nativeName).toBe("Polski");
  });

  it("resolves only after the app has switched", async () => {
    const adapter = appLocaleAdapter();
    expect(adapter.currentLocale).toBe("en");
    await adapter.onLocale("sv");
    expect(getLocale()).toBe("sv");
    expect(appLocaleAdapter().currentLocale).toBe("sv");
  });

  it("rejects a language the app does not have and keeps the current one", async () => {
    await switchAppLocale("de");
    await expect(switchAppLocale("xx")).rejects.toThrow(/Unsupported language: xx/);
    expect(getLocale()).toBe("de");
  });
});

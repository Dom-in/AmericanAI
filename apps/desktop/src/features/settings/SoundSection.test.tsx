import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { NotifyPrefs } from "@/lib/api-notify";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";
import { SoundSection, testResult } from "./SoundSection";

const saved: NotifyPrefs = { enabled: true, kinds: {}, quiet_hours: null, critical_bypasses_quiet_hours: false, approvals_bypass_quiet_hours: false, suppress_when_focused: true, focus: "digest", digest_every_mins: 30, remind_after_hours: 4, sound: true };

function button(draft: Partial<NotifyPrefs>, stored: Partial<NotifyPrefs> = {}): string {
  const out = renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <SoundSection draft={{ ...saved, ...stored, ...draft }} saved={{ ...saved, ...stored }} set={() => {}} />
    </QueryClientProvider>,
  );
  return /<button[^>]*class="btn[^>]*>/.exec(out)?.[0] ?? "";
}

describe("SoundSection", () => {
  it("tests what is saved, not unsaved changes or notifications that are off", () => {
    expect(button({})).not.toContain("disabled");
    expect(button({ sound: false })).toContain("disabled");
    expect(button({}, { enabled: false })).toContain("disabled");
  });

  it("says why a test made no sound", () => {
    const night = { start: "22:00:00", end: "07:00:00" };
    const at = new Date(2026, 11, 21, 23);
    expect(testResult(true, saved, at)).toContain("Windows notification sound");
    expect(testResult(false, { ...saved, sound: false, quiet_hours: night }, at)).toContain("sound is off");
    expect(testResult(false, { ...saved, quiet_hours: night }, at)).toContain("quiet hours are on");
    expect(testResult(false, saved, at)).toBe("Without a sound.");
  });

  it("fits in a notification in every language (the backend cuts at 80 characters)", async () => {
    for (const { code } of LOCALES) {
      await loadLocale(code);
      for (const key of ["notifySound.testTitle", "notifySound.testBody"]) {
        const text = messagesOf(code).get(key);
        expect(typeof text === "string" && text.length > 0 && text.length <= 80, `${code} ${key}`).toBe(true);
      }
    }
  });
});

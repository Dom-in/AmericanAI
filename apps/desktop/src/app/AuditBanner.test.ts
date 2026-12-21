import { describe, expect, it } from "vitest";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

// The buttons that open /audit must name the page they open (its title), in every language.
describe("buttons that open the security log", () => {
  for (const { code } of LOCALES) {
    it(`name the page title in ${code}`, () => {
      const m = messagesOf(code);
      const title = String(m.get("audit.title")).toLocaleLowerCase(code);
      for (const key of ["app.openAuditLog", "checkup.storage.auditLink"]) {
        expect(String(m.get(key)).toLocaleLowerCase(code)).toContain(title);
      }
    });
  }
});

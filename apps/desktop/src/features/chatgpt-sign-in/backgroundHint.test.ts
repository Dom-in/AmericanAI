import { expect, it } from "vitest";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";

// S144: once employees may use the plan, anyone who may change an employee's AI can put any
// employee on it. The switch's hint says so, in every language.
it("says who can then put employees on the plan, in every language", async () => {
  const hint = (code: (typeof LOCALES)[number]["code"]) => String(messagesOf(code).get("chatgptSignIn.backgroundHint"));
  expect(hint("en")).toContain("anyone who may change an employee's AI (admins, and managers in their companies) can put any employee on your plan");
  for (const { code } of LOCALES) {
    await loadLocale(code);
    // Two sentences before, one more now.
    expect(hint(code).split(/[.!?]\s/).length, code).toBeGreaterThanOrEqual(3);
  }
});

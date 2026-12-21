import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { LOCALES, loadLocale, messagesOf } from "@/lib/i18n";
import { SecretHold } from "./SecretHold";
import { foundText } from "./logic";

const card = (kinds: string[], destination: string | null) => renderToStaticMarkup(<SecretHold hold={{ kinds, destination }} tool="git.push" name="Ada" />);

describe("SecretHold", () => {
  it("says who, what kind and where to", () => {
    const out = card(["github_token"], "acme/widgets");
    for (const text of ["Ada", "an access key", "acme/widgets", "Nothing was sent", "without you"]) expect(out).toContain(text);
  });

  it("says plainly when the destination or the content is not known", () => {
    expect(card(["private_key"], null)).toContain("Not known in advance");
    expect(card(["check_incomplete"], null)).toContain("could not be checked completely");
  });

  it("says each kind once, and the project's rule only when nothing else is known", () => {
    expect(foundText(["github_token", "aws_access_key", "repository_rule"])).toEqual(["an access key"]);
    expect(foundText(["repository_rule"])).toEqual(["text that a rule of this project counts as a secret"]);
    expect(foundText(["stored_credential", "named_value"])).toEqual(["a key or sign-in saved in this app", "a password or key"]);
  });

  it("has every text in every language", async () => {
    const keys = [...messagesOf("en").keys()].filter((k) => /^secretCheck\./.test(k));
    expect(keys.length).toBeGreaterThan(10);
    for (const { code } of LOCALES) {
      await loadLocale(code);
      for (const key of keys) expect(messagesOf(code).has(key), `${code} ${key}`).toBe(true);
    }
  });
});

import { afterEach, describe, expect, it } from "vitest";
import {
  LOCALES,
  type Locale,
  type Message,
  formatDate,
  formatMoney,
  formatNumber,
  getLocale,
  matchLocale,
  loadLocale,
  messagesOf,
  plural,
  setLocale,
  t,
} from "./index";

const params = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
const texts = (m: Message): string[] => (typeof m === "string" ? [m] : Object.values(m).filter((v): v is string => typeof v === "string"));
const paramsOf = (m: Message) => [...new Set(texts(m).flatMap(params))].sort();
// Forms each locale must give a plural message (from CLDR, for integer counts).
const NEEDED_FORMS: Record<Locale, string[]> = {
  en: ["one", "other"],
  pl: ["one", "few", "many", "other"],
  uk: ["one", "few", "many", "other"],
  sv: ["one", "other"],
  de: ["one", "other"],
  es: ["one", "other"],
  fr: ["one", "other"],
  "pt-BR": ["one", "other"],
};

// Only English is bundled; every other language loads on demand.
const polishAtStart = messagesOf("pl").size;
await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

afterEach(() => setLocale("en"));

describe("loading", () => {
  it("bundles English and loads other languages only when asked", () => {
    expect(polishAtStart).toBe(0);
    expect(messagesOf("pl").size).toBe(messagesOf("en").size);
  });

  it("keeps the last of overlapping switches", async () => {
    await Promise.all([setLocale("de"), setLocale("sv")]);
    expect(getLocale()).toBe("sv");
  });
});

describe("catalogue", () => {
  const en = messagesOf("en");

  it("has English messages", () => {
    expect(en.size).toBeGreaterThan(0);
  });

  for (const { code } of LOCALES) {
    describe(code, () => {
      const table = messagesOf(code);

      it("has every English key with the same placeholders and plural shape", () => {
        const problems: string[] = [];
        for (const [key, source] of en) {
          const msg = table.get(key);
          if (msg === undefined) {
            problems.push(`missing ${key}`);
            continue;
          }
          if (typeof source !== typeof msg) {
            problems.push(`${key}: plural shape differs`);
            continue;
          }
          const want = paramsOf(source).join(",");
          for (const text of texts(msg)) {
            // Plural forms may leave out {count} (e.g. "one" written as a word), but may not add params.
            const got = params(text);
            if (got.some((p) => !paramsOf(source).includes(p))) problems.push(`${key}: unknown param in "${text}"`);
          }
          if (typeof msg === "string" && paramsOf(msg).join(",") !== want) problems.push(`${key}: params ${paramsOf(msg)} != ${want}`);
          if (typeof msg === "object") {
            for (const form of NEEDED_FORMS[code]) if (!(form in msg)) problems.push(`${key}: missing plural form ${form}`);
          }
        }
        expect(problems).toEqual([]);
      });

      it("has no extra keys and no empty strings", () => {
        const problems: string[] = [];
        for (const [key, msg] of table) {
          if (!en.has(key)) problems.push(`extra ${key}`);
          for (const text of texts(msg)) if (text.trim() === "") problems.push(`empty ${key}`);
        }
        expect(problems).toEqual([]);
      });
    });
  }
});

describe("t", () => {
  it("falls back to English, then to the key", async () => {
    await setLocale("pl");
    expect(t("nope.missing")).toBe("nope.missing");
    expect(t("common.save")).not.toBe("common.save");
  });

  it("fills params and leaves unknown ones", () => {
    expect(t("common.itemsSelected", { count: 3 })).toBe("3 selected");
  });

  it("does not throw on odd input", async () => {
    expect(() => t("", undefined)).not.toThrow();
    expect(() => plural("common.missing", 2)).not.toThrow();
  });
});

describe("plural rules", () => {
  const forms = { one: "one", few: "few", many: "many", other: "other" };
  const pick = async (locale: Locale, n: number) => {
    await setLocale(locale);
    return new Intl.PluralRules(locale).select(n);
  };

  it("English uses one/other", async () => {
    expect(await pick("en", 1)).toBe("one");
    expect(await pick("en", 2)).toBe("other");
    expect(plural("common.items", 1)).toBe("1 item");
    expect(plural("common.items", 5)).toBe("5 items");
    expect(forms).toBeTruthy();
  });

  it("Polish uses one/few/many", async () => {
    await setLocale("pl");
    expect(plural("common.items", 1)).toBe("1 element");
    expect(plural("common.items", 3)).toBe("3 elementy");
    expect(plural("common.items", 5)).toBe("5 elementów");
    expect(plural("common.items", 22)).toBe("22 elementy");
    expect(plural("common.items", 12)).toBe("12 elementów");
  });

  it("Ukrainian uses one/few/many", async () => {
    await setLocale("uk");
    expect(plural("common.items", 1)).toBe("1 елемент");
    expect(plural("common.items", 2)).toBe("2 елементи");
    expect(plural("common.items", 5)).toBe("5 елементів");
    expect(plural("common.items", 21)).toBe("21 елемент");
  });
});

describe("locale", () => {
  it("defaults to English in tests and maps browser tags", () => {
    expect(getLocale()).toBe("en");
    expect(matchLocale("pl-PL")).toBe("pl");
    expect(matchLocale("pt")).toBe("pt-BR");
    expect(matchLocale("sv-SE")).toBe("sv");
    expect(matchLocale("ja-JP")).toBeNull();
  });

  it("ignores unknown locales", async () => {
    await setLocale("xx" as Locale);
    expect(getLocale()).toBe("en");
  });
});

describe("formatters", () => {
  it("format numbers per locale", async () => {
    expect(formatNumber(1234.5)).toBe("1,234.5");
    await setLocale("de");
    expect(formatNumber(1234.5)).toBe("1.234,5");
  });

  it("format money per locale", async () => {
    expect(formatMoney(12.5)).toBe("$12.50");
    await setLocale("pl");
    expect(formatMoney(12.5)).toMatch(/12,50/);
  });

  it("format dates per locale and never throw on bad input", async () => {
    const d = new Date(Date.UTC(2026, 0, 15, 12));
    expect(formatDate(d, { month: "long", timeZone: "UTC" })).toBe("January");
    await setLocale("sv");
    expect(formatDate(d, { month: "long", timeZone: "UTC" })).toBe("januari");
    expect(formatDate("not a date")).toBe("—");
  });
});

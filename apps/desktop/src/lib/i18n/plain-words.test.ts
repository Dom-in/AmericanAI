/**
 * Plain words. The app is for people who have never run an AI company before, so its text says what a
 * thing does instead of using our internal names ("AI service", not "provider").
 *
 * This test finds the words below in every language file. If it stops you, use the suggested words.
 * It also reads the files that keep a copy of the English text in code.
 */
import { describe, expect, it } from "vitest";
import failuresSource from "../failures.ts?raw";
import resourcesSource from "../resources.ts?raw";
import wizardSource from "@/features/company-wizard/logic.ts?raw";
import chainSource from "@/features/fallback-blocks/logic.ts?raw";
import { LOCALES, type Locale, type Message, loadLocale, messagesOf } from "./index";

/** What to write instead, by meaning. The word in each language is in AVOID. */
const SAY = {
  service: "AI service / usługa AI / AI-tjänst / KI-Dienst / servicio de IA / service d'IA / сервіс ШІ / serviço de IA (or name the company)",
  app: "the app (what chooses the account and model)",
  address: "address / adres / adress / Adresse / dirección / adresse / адреса / endereço",
  backup: "backup model, backup order",
  passwords: "key, or your computer's protected password store",
  permission: "permission, or what it may do",
  abilities: "what it can do",
  choosing: "choosing a model",
  paused: "paused after errors",
  practice: "practice mode / tryb próbny / övningsläge / Übungsmodus / modo de práctica / mode d'essai / пробний режим / modo de teste",
  run: "praca (what an employee does on a task) or uruchomienie (an automation)",
  other: "say what it does, in everyday words",
} as const;

type Rule = [pattern: string, say: keyof typeof SAY];

/** Patterns match whole words; `*` stands for any ending. Case does not matter. */
const AVOID: Record<Locale, Rule[]> = {
  en: [
    ["gateway*", "service"],
    ["provider*", "service"],
    ["router", "app"],
    ["routing", "choosing"],
    ["endpoint*", "address"],
    ["fallback*", "backup"],
    ["credential*", "passwords"],
    ["grant", "permission"],
    ["grants", "permission"],
    ["capability", "abilities"],
    ["capabilities", "abilities"],
    ["cooldown*", "paused"],
    ["cooling down", "paused"],
    ["mock", "practice"],
    ["scripted echo*", "practice"],
    ["discover models", "other"],
    ["model registry", "other"],
    ["lease*", "other"],
    ["staffing", "other"],
    ["worktree*", "other"],
    ["runtime*", "other"],
    ["payload*", "other"],
    ["heartbeat*", "other"],
  ],
  pl: [
    ["dostawc*", "service"],
    ["router*", "app"],
    ["routing*", "choosing"],
    ["endpoint*", "address"],
    ["punkt* końcow*", "address"],
    ["fallback*", "backup"],
    ["poświadcze*", "passwords"],
    ["dzierżaw*", "other"],
    ["obsadz*", "other"],
    ["przebieg*", "run"],
    ["worktree*", "other"],
    ["rejestr* modeli", "other"],
  ],
  sv: [
    ["leverantör*", "service"],
    ["routern", "app"],
    ["routning*", "choosing"],
    ["slutpunkt*", "address"],
    ["autentiseringsuppgift*", "passwords"],
    ["worktree*", "other"],
  ],
  de: [
    ["anbieter*", "service"],
    ["router*", "app"],
    ["routing*", "choosing"],
    ["endpunkt*", "address"],
    ["anmeldeinformation*", "passwords"],
    ["anmeldedaten*", "passwords"],
    ["abkühl*", "paused"],
    ["worktree*", "other"],
  ],
  es: [
    ["proveedor*", "service"],
    ["enrutador*", "app"],
    ["enrutamiento*", "choosing"],
    ["endpoint*", "address"],
    ["credencial*", "passwords"],
    ["enfriamiento*", "paused"],
    ["worktree*", "other"],
  ],
  fr: [
    ["fournisseur*", "service"],
    ["routeur*", "app"],
    ["routage*", "choosing"],
    ["point* de terminaison", "address"],
    ["magasin d'identifiants", "passwords"],
    ["gestionnaire d'identifiants", "passwords"],
    ["worktree*", "other"],
  ],
  uk: [
    ["постачальник*", "service"],
    ["маршрутизатор*", "app"],
    ["маршрутизаці*", "choosing"],
    ["кінцев* точк*", "address"],
    ["облікових даних", "passwords"],
    ["worktree*", "other"],
  ],
  "pt-BR": [
    ["provedor*", "service"],
    ["fornecedor*", "service"],
    ["roteador*", "app"],
    ["roteamento*", "choosing"],
    ["endpoint*", "address"],
    ["fallback*", "backup"],
    ["credencia*", "passwords"],
    ["worktree*", "other"],
  ],
};

const toRegex = (pattern: string) => {
  const body = pattern.split(" ").map((w) => w.replace("*", "[\\p{L}]*")).join("\\s+");
  return new RegExp(`(?<![\\p{L}\\p{N}])${body}(?![\\p{L}\\p{N}])`, "iu");
};
const RULES = Object.fromEntries(Object.entries(AVOID).map(([l, rules]) => [l, rules.map(([p, say]) => ({ re: toRegex(p), say }))])) as Record<Locale, { re: RegExp; say: keyof typeof SAY }[]>;
const textsOf = (m: Message): string[] => (typeof m === "string" ? [m] : Object.values(m).filter((v): v is string => typeof v === "string"));

/** The word to avoid in a text and what to write instead. {params} are names in code, not words on screen. */
function jargonIn(locale: Locale, text: string): string | null {
  const shown = text.replace(/\{\w+\}/g, "…");
  for (const { re, say } of RULES[locale]) {
    const hit = re.exec(shown);
    if (hit) return `"${hit[0]}" → ${SAY[say]}`;
  }
  return null;
}

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));

const findings: string[] = [];
for (const { code } of LOCALES) {
  for (const [key, message] of messagesOf(code)) {
    for (const text of textsOf(message)) {
      const problem = jargonIn(code, text);
      if (problem) findings.push(`${code} ${key}: ${problem}`);
    }
  }
}

describe("plain words", () => {
  it("finds a word in any form, but not inside other words or {params}", () => {
    expect(jargonIn("en", "Every Provider you use")).toContain("AI service");
    expect(jargonIn("en", "OpenRouter was released by {provider}")).toBeNull();
    expect(jargonIn("pl", "Wybierz dostawcę")).toContain("usługa AI");
    expect(jargonIn("uk", "адреса кінцевої точки")).toContain("адреса");
  });

  it("has no jargon in any language", () => {
    expect(findings).toEqual([]);
  });

  it("has no jargon in the English text kept in code", () => {
    const files = { failures: failuresSource, resources: resourcesSource, "company-wizard": wizardSource, "fallback-blocks": chainSource };
    const hits = Object.entries(files).flatMap(([file, source]) => {
      // Sentences and labels start with a capital; ids such as "provider" do not.
      return [...source.matchAll(/"([A-Z][^"\n]*)"/g)].flatMap(([, text]) => {
        const problem = jargonIn("en", text!);
        return problem ? [`${file} "${text}": ${problem}`] : [];
      });
    });
    expect(hits).toEqual([]);
  });
});

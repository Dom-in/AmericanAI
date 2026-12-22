/**
 * Which three first messages an empty chat offers. No JSX; tested in `FirstMessages.test.tsx`.
 *
 * The job title decides. Every suggestion can be answered in the chat alone: none needs a
 * folder, a repository, the web or a connected account, so it works for a new employee
 * without any rights. No model is called to make them.
 */
import { foldText } from "./people";

export const FIRST_MESSAGE_SETS = ["study", "customers", "lead", "test", "write", "research", "design", "numbers", "code", "general"] as const;
export type FirstMessageSet = (typeof FIRST_MESSAGE_SETS)[number];
export const FIRST_MESSAGES = ["one", "two", "three"] as const;

/**
 * Beginnings of words in a job title, in the languages of the app. The first line that matches
 * wins, so "Test Writer" tests and "Code Reviewer" codes. A trailing `$` means the whole word.
 */
const WORDS: readonly (readonly [FirstMessageSet, string])[] = [
  ["general", "sound audio composer music kompozytor"],
  ["study", "study quiz tutor teacher nauk nauczyciel korepetytor larare lehrer nachhilfe professeur enseignant profesor professor вчител викладач репетитор"],
  ["customers", "customer client community support shop$ booking review$ klient obslug sklep sprzedaw kund kassor verkauf vendeu vended soporte atencion atendimento suporte cliente підтрим клієнт продав"],
  ["lead", "chief ceo$ director manager lead$ leader coordinator producer president boss$ dyrektor kierowni menedzer menadzer szef prezes koordynator direktor chefe$ projektled geschaftsfuhr leiter projektleiter directeur directrice responsable jefe$ jefa$ gerente coordina diretor coorden директор менеджер керівни координатор"],
  ["test", "test qa$ quality security audit jakos kvalitet qualitat qualite calidad qualidade тест якост"],
  ["code", "code codeur"],
  ["write", "writer editor scriptwriter copywriter author content summar documentation marketing pisarz pisark redaktor redaktork autor tekst skribent forfattar texter redakt redact escritor redator письменни редактор копірайтер автор"],
  ["research", "research analyst review source citation literature badacz analityk analitycz forsk forscher analytiker analyti chercheu analyste investiga analista pesquis дослідни аналіти"],
  ["design", "design artist animator ux$ ui$ projektant projektantk grafi disen concept дизайн"],
  ["numbers", "data$ statist market financ account bookkeep budget sales seo$ ksiegow finans buchhalt comptab contab contador економіст бухгалтер фінанс"],
  ["code", "developer engineer programmer scripter rust devops database backend frontend fixer software programist deweloper inzynier utveckl entwickl ingenieur developpeu desarrolla programad desenvolved engenheir розробни програміст інженер"],
];

const RULES = WORDS.map(([set, words]) => {
  const any = foldText(words)
    .split(" ")
    .map((w) => (w.endsWith("$") ? `${w.slice(0, -1)}(?!\\p{L})` : w))
    .join("|");
  return [set, new RegExp(`(?<!\\p{L})(?:${any})`, "u")] as const;
});

/** The set that suits a job title; a title nobody foresaw gets the general one. */
export function firstMessageSet(title: string): FirstMessageSet {
  const text = foldText(title);
  return RULES.find(([, words]) => words.test(text))?.[0] ?? "general";
}

/**
 * The message box after choosing `text`. What the owner typed is kept, with the choice below it;
 * a choice that was not changed (`untouched`) gives way to the next one.
 */
export function withChoice(draft: string, text: string, untouched: string | null): string {
  return draft.trim() === "" || draft === untouched ? text : `${draft.trimEnd()}\n\n${text}`;
}

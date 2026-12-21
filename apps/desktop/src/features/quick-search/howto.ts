/**
 * "How do I…?" in quick search (Ctrl+K): plain questions, each with one sentence and the
 * screen where it is done. Written by us; no model is called and nothing is sent.
 *
 * Only questions whose answer works in this version belong here. The buttons an answer names
 * are the labels of the screens themselves (`names`), so a renamed button is renamed here too.
 */
import { t } from "@/lib/i18n";
import type { PaletteCommand } from "@/lib/palette";
import { foldText } from "@/features/chat/people";

export interface HowTo {
  id: string;
  /** The screen it opens. */
  to: string;
  /** Values for the sentence: the label on the screen it speaks of. */
  names?: () => Record<string, string>;
}

export const HOW_TOS: readonly HowTo[] = [
  { id: "hire", to: "/employees", names: () => ({ button: t("org.hire") }) },
  { id: "task", to: "/tasks", names: () => ({ button: t("tasks.newTask") }) },
  { id: "approve", to: "/reviews" },
  { id: "stop", to: "/agents", names: () => ({ button: t("app.stop") }) },
  { id: "cost", to: "/analytics", names: () => ({ label: t("records.usage.cost") }) },
  { id: "limit", to: "/budgets", names: () => ({ button: t("budgets.addCap") }) },
  { id: "account", to: "/connections", names: () => ({ button: t("accounts.addAccount") }) },
  { id: "model", to: "/employees", names: () => ({ label: t("companies.chainPanelTitle") }) },
  { id: "schedule", to: "/workflows", names: () => ({ button: t("records.auto.new"), choice: t("records.auto.start.schedule") }) },
  { id: "notify", to: "/settings?tab=alerts", names: () => ({ label: t("notifySettings.enabled") }) },
  { id: "oldChats", to: "/chat?people=1" },
  { id: "language", to: "/settings?tab=look", names: () => ({ label: t("settings.language") }) },
];

const words = (text: string) => foldText(text).split(/[^\p{L}\p{N}]+/u).filter(Boolean);

/** A typed word and a listed word stem, in either direction: "accounts" and "accou" both find "account". */
const meets = (word: string, stem: string) => word.length >= 3 && (word.startsWith(stem) || stem.startsWith(word));

/** Whether the query is asked as a question: it starts like "How do I…" in the current language. */
export function isQuestion(query: string): boolean {
  return query.trim() === "?" || words(query)[0] === words(t("howTo.opener"))[0];
}

/**
 * The questions that `query` asks, best first; ties keep the order above. A bare "how do I"
 * lists them all. An empty query finds nothing.
 */
export function findHowTos(query: string): HowTo[] {
  const filler = new Set(words(`${t("howTo.opener")} ${t("howTo.filler")}`));
  const typed = words(query).filter((w) => !filler.has(w));
  if (typed.length === 0) return isQuestion(query) ? [...HOW_TOS] : [];
  const scored = HOW_TOS.map((h) => {
    const stems = words(t(`howTo.${h.id}.words`));
    return { h, score: typed.filter((w) => stems.some((s) => meets(w, s))).length };
  });
  const best = Math.max(...scored.map((s) => s.score));
  return best === 0 ? [] : scored.filter((s) => s.score === best).map((s) => s.h);
}

export function howToCommands(query: string, go: (to: string) => void): PaletteCommand[] {
  return findHowTos(query).map((h) => ({ id: `how-${h.id}`, section: t("howTo.section"), title: t(`howTo.${h.id}.ask`), hint: t(`howTo.${h.id}.how`, h.names?.()), long: true, run: () => go(h.to) }));
}

/**
 * Puts the answers with what else was found. What carries the typed name stays on top in its own
 * order; the answers come first only for a question, or when nothing found has the name.
 */
export function withHowTos(found: readonly PaletteCommand[], answers: readonly PaletteCommand[], query: string): PaletteCommand[] {
  const q = foldText(query);
  const named = found.some((c) => ` ${foldText(c.title)}`.includes(` ${q}`));
  return named && !isQuestion(query) ? [...found, ...answers] : [...answers, ...found];
}

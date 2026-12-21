/**
 * The marketplace's own text in the chosen language. AmericanAI's catalogue of apps and its own
 * skills carry a translated one-line summary per language (`summaries`); everything else a card or
 * page shows from the catalogue (descriptions, rules, capabilities) stays in English.
 */
import { getLocale, type Locale } from "@/lib/i18n";

/** Translated summaries, keyed by locale. English is the entry's own `summary`. */
export type Summaries = Partial<Record<Locale, string>>;

const ENGLISH: Locale = "en";

/** The one-line summary in `locale`, or the English one when there is no translation. */
export function localSummary(item: { summary: string; summaries?: Summaries | null }, locale: Locale = getLocale()): string {
  const translated = locale === ENGLISH ? undefined : item.summaries?.[locale]?.trim();
  return translated || item.summary;
}

/** Whether catalogue details (written in English) need a note saying so in `locale`. */
export function detailsAreForeign(locale: Locale = getLocale()): boolean {
  return locale !== ENGLISH;
}

/** `<package id>/<skill>` -> translated summary, for AmericanAI's own skills that have one in `locale`. */
export function ownSkillSummaries(items: readonly { package_id: string; skill: string | null; summary: string; summaries?: Summaries | null }[], locale: Locale = getLocale()): Map<string, string> {
  const out = new Map<string, string>();
  if (!detailsAreForeign(locale)) return out;
  for (const item of items) {
    const text = item.skill ? item.summaries?.[locale]?.trim() : undefined;
    if (item.skill && text) out.set(`${item.package_id}/${item.skill}`, text);
  }
  return out;
}

/**
 * The language list shared by first-run setup and the getting-started guide:
 * native names as a radio group, one Tab stop, arrow keys move and choose.
 */
import { Check } from "lucide-react";
import { cx } from "@/components/ui";
import { useRoving } from "@/lib/roving";
import type { LocaleOption } from "./types";
import "./first-run.css";

export interface LanguageChoiceProps {
  locales: readonly LocaleOption[];
  value: string;
  onChange: (code: string) => void;
  /** Accessible name of the group. */
  label: string;
  /** While a choice is loading, the list ignores further input. */
  busy?: boolean;
}

export function LanguageChoice({ locales, value, onChange, label, busy = false }: LanguageChoiceProps) {
  const choose = (code: string) => {
    if (!busy && code !== value) onChange(code);
  };
  const item = useRoving({
    count: locales.length,
    selectedIndex: locales.findIndex((l) => l.code === value),
    onMove: (i) => {
      const l = locales[i];
      if (l) choose(l.code);
    },
    orientation: "vertical",
  });
  return (
    <div className="fr-langs" role="radiogroup" aria-label={label} aria-busy={busy || undefined}>
      {locales.map((l, i) => {
        const selected = l.code === value;
        return (
          <button key={l.code} type="button" role="radio" aria-checked={selected} lang={l.code} className={cx("fr-lang", selected && "is-selected")} onClick={() => choose(l.code)} {...item(i)}>
            <span className="fr-lang-name">{l.nativeName}</span>
            {l.englishName && l.englishName !== l.nativeName && (
              <span className="fr-lang-en" lang="en">
                {l.englishName}
              </span>
            )}
            {selected && <Check size={14} aria-hidden className="fr-lang-check" />}
          </button>
        );
      })}
    </div>
  );
}

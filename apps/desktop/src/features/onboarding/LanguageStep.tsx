/**
 * Language, first thing in the getting-started guide. Choosing waits for the
 * language to load and switch (first-run `onLocale`); on failure the old one
 * stays selected and the reason is shown.
 */
import { useState } from "react";
import { Status } from "@/components/ui";
import { useLocale, useT } from "@/lib/i18n";
import { LanguageChoice } from "../first-run/LanguageChoice";
import { appLocaleAdapter } from "../first-run/locale";

export function LanguageStep() {
  const t = useT();
  const locale = useLocale();
  const [pending, setPending] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { locales = [], onLocale } = appLocaleAdapter();

  const choose = async (code: string) => {
    setPending(code);
    setError(null);
    try {
      await onLocale(code);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setPending(null);
    }
  };

  return (
    <section className="onboard-language" aria-labelledby="onboard-language-title">
      <h2 id="onboard-language-title" className="onboard-language-title">
        {t("settings.language")}
      </h2>
      <p className="muted">{t("onboarding.language.intro")}</p>
      <LanguageChoice locales={locales} value={pending ?? locale} busy={pending !== null} label={t("onboarding.language.group")} onChange={(code) => void choose(code)} />
      <p className="onboard-language-error" role="alert">
        {error && <Status tone="danger">{t("onboarding.language.failed", { reason: error })}</Status>}
      </p>
    </section>
  );
}

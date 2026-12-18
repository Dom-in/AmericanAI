/**
 * The language part of `FirstRunAdapter`, backed by the app's i18n. Choosing a
 * language resolves only once its messages have loaded and the app has switched,
 * so a caller that awaits `onLocale` can report a failure and keep the old choice.
 */
import { LOCALES, getLocale, setLocale, type Locale } from "@/lib/i18n";
import type { FirstRunAdapter, LocaleOption } from "./types";

/** The app's languages as first-run options, by native name. */
export const APP_LOCALES: readonly LocaleOption[] = LOCALES.map((l) => ({ code: l.code, nativeName: l.name }));

function isLocale(code: string): code is Locale {
  return LOCALES.some((l) => l.code === code);
}

/** Switch the app language and wait for it. Rejects for a code the app does not have, or when loading fails. */
export async function switchAppLocale(code: string): Promise<void> {
  if (!isLocale(code)) throw new Error(`Unsupported language: ${code}`);
  await setLocale(code);
}

/** `locales`, `currentLocale` and `onLocale` for `<FirstRun adapter>`. */
export function appLocaleAdapter(): Pick<FirstRunAdapter, "locales" | "currentLocale" | "onLocale"> {
  return { locales: APP_LOCALES, currentLocale: getLocale(), onLocale: switchAppLocale };
}

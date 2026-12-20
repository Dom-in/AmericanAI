/**
 * Multi-language support. English is the source; every other locale is a translation of it.
 *
 * Messages live in `locales/<locale>/<namespace>.ts` (`export default { key: "text {param}" }`)
 * and are used as `t("<namespace>.<key>")`. A plural message is an object
 * `{ zero?, one, few?, many?, other }`, picked with Intl.PluralRules via `plural()`.
 * A missing key falls back to English, then to the key itself; nothing here throws.
 */
import { useSyncExternalStore } from "react";

export type Locale = "en" | "pl" | "sv" | "de" | "es" | "fr" | "uk" | "pt-BR";

export const LOCALES: readonly { code: Locale; name: string }[] = [
  { code: "en", name: "English" },
  { code: "pl", name: "Polski" },
  { code: "sv", name: "Svenska" },
  { code: "de", name: "Deutsch" },
  { code: "es", name: "Español" },
  { code: "fr", name: "Français" },
  { code: "uk", name: "Українська" },
  { code: "pt-BR", name: "Português (Brasil)" },
];

export type PluralMessage = { zero?: string; one: string; two?: string; few?: string; many?: string; other: string };
export type Message = string | PluralMessage;
export type Messages = Record<string, Message>;
export type Params = Record<string, string | number>;

const STORAGE_KEY = "americanai.locale";
const CODES = new Set<string>(LOCALES.map((l) => l.code));

// --- Catalogue: locale -> "namespace.key" -> message -------------------------------------------
// English is the fallback for every lookup, so it is bundled with the app. Every other language is
// its own chunk (`locales/<locale>.ts` gathers that locale's namespaces) and loads when chosen.
const english = import.meta.glob<{ default: Messages }>("./locales/en/*.ts", { eager: true });
const loaders = import.meta.glob<{ default: Record<string, { default: Messages }> }>("./locales/*.ts");
const catalogue = new Map<string, Map<string, Message>>();
const loading = new Map<Locale, Promise<void>>();

function addLocale(locale: string, modules: Record<string, { default: Messages }>): void {
  const table = new Map<string, Message>();
  for (const [path, mod] of Object.entries(modules)) {
    const ns = /([^/]+)\.ts$/.exec(path)?.[1];
    if (!ns) continue;
    for (const [key, value] of Object.entries(mod.default ?? {})) table.set(`${ns}.${key}`, value);
  }
  catalogue.set(locale, table);
}
addLocale("en", english);

/** Loads one locale's messages (English is always loaded). Rejects when its chunk cannot be read. */
export function loadLocale(locale: Locale): Promise<void> {
  if (catalogue.has(locale)) return Promise.resolve();
  let pending = loading.get(locale);
  if (!pending) {
    const loader = loaders[`./locales/${locale}.ts`];
    if (!loader) return Promise.reject(new Error(`No messages for locale ${locale}`));
    pending = loader().then(
      (mod) => addLocale(locale, mod.default),
      (error: unknown) => {
        loading.delete(locale); // allow a retry
        throw error;
      },
    );
    loading.set(locale, pending);
  }
  return pending;
}

/** For tests and tools: every message of one locale, keyed "namespace.key" (empty until loaded). */
export function messagesOf(locale: Locale): ReadonlyMap<string, Message> {
  return catalogue.get(locale) ?? new Map();
}

// --- Current locale ------------------------------------------------------------------------------
/** Maps a BCP 47 tag such as "pl-PL", "pt-BR", "pt" or "en-GB" to a supported locale. */
export function matchLocale(tag: string | null | undefined): Locale | null {
  if (!tag) return null;
  if (CODES.has(tag)) return tag as Locale;
  const lower = tag.toLowerCase();
  if (lower.startsWith("pt")) return "pt-BR";
  const base = lower.split(/[-_]/)[0] ?? "";
  if (base === "sv" || base === "pl" || base === "de" || base === "es" || base === "fr" || base === "uk" || base === "en") return base;
  return null;
}

function storage(): Storage | null {
  try {
    return typeof localStorage === "undefined" ? null : localStorage;
  } catch {
    return null;
  }
}

function initialLocale(): Locale {
  const saved = matchLocale(storage()?.getItem(STORAGE_KEY));
  if (saved) return saved;
  const nav = typeof navigator === "undefined" ? undefined : navigator;
  // Tests run in English so text assertions stay stable.
  if (import.meta.env?.MODE === "test") return "en";
  for (const tag of nav?.languages ?? (nav?.language ? [nav.language] : [])) {
    const found = matchLocale(tag);
    if (found) return found;
  }
  return "en";
}

// Starts in English; `initLocale()` switches to the saved or system language once its messages load.
let current: Locale = "en";
let requested: Locale = "en";
if (typeof document !== "undefined") document.documentElement.lang = current;
const listeners = new Set<() => void>();

export function getLocale(): Locale {
  return current;
}

function apply(locale: Locale): void {
  if (locale === current) return;
  current = locale;
  if (typeof document !== "undefined") document.documentElement.lang = locale;
  listeners.forEach((l) => l());
}

/**
 * Switches the language once its messages have loaded, and remembers the choice. When several
 * switches overlap, the last one wins. Rejects (keeping the current language) if loading fails.
 */
export async function setLocale(locale: Locale): Promise<void> {
  if (!CODES.has(locale)) return;
  requested = locale;
  await loadLocale(locale);
  if (requested !== locale) return;
  try {
    storage()?.setItem(STORAGE_KEY, locale);
  } catch {
    // Storage full or blocked: the choice lasts for this session only.
  }
  apply(locale);
}

/** Loads the saved or system language before the first render. Falls back to English if it cannot load. */
export async function initLocale(): Promise<void> {
  const locale = initialLocale();
  if (locale === "en") return;
  requested = locale;
  try {
    await loadLocale(locale);
  } catch (error) {
    console.error(`Could not load the ${locale} messages; showing English.`, error);
    return;
  }
  if (requested === locale) apply(locale);
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Re-renders the caller when the locale changes. */
export function useLocale(): Locale {
  return useSyncExternalStore(subscribe, getLocale, getLocale);
}

// --- Lookup --------------------------------------------------------------------------------------
function lookup(key: string): Message | undefined {
  return catalogue.get(current)?.get(key) ?? catalogue.get("en")?.get(key);
}

function interpolate(text: string, params?: Params): string {
  if (!params) return text;
  return text.replace(/\{(\w+)\}/g, (whole, name: string) => {
    const value = params[name];
    if (value === undefined) return whole;
    // Integers are written as is (ids, limits, years); pass formatNumber(n) for grouped digits.
    if (typeof value === "number") return Number.isInteger(value) ? String(value) : formatNumber(value);
    return value;
  });
}

const pluralRules = new Map<string, Intl.PluralRules>();
function pluralCategory(count: number): Intl.LDMLPluralRule {
  let rules = pluralRules.get(current);
  if (!rules) pluralRules.set(current, (rules = new Intl.PluralRules(current)));
  return rules.select(count);
}

function pickPlural(message: PluralMessage, count: number): string {
  if (count === 0 && message.zero !== undefined) return message.zero;
  const category = pluralCategory(count);
  return message[category] ?? message.other;
}

/** Translates `"<namespace>.<key>"`, filling `{param}` placeholders. A plural message is read with `count`. */
export function t(key: string, params?: Params): string {
  const message = lookup(key);
  if (message === undefined) return key;
  if (typeof message === "string") return interpolate(message, params);
  const count = Number(params?.count ?? 0);
  return interpolate(pickPlural(message, count), { ...params, count: params?.count ?? count });
}

/** Translates a plural message for `count`; `{count}` is available in the text. */
export function plural(key: string, count: number, params?: Params): string {
  return t(key, { ...params, count });
}

export type TFunction = typeof t;

/** `t`, re-rendering the component when the locale changes. */
export function useT(): TFunction {
  useLocale();
  return t;
}

// --- Formatting ----------------------------------------------------------------------------------
const numberFormats = new Map<string, Intl.NumberFormat>();
const dateFormats = new Map<string, Intl.DateTimeFormat>();

/** The tag handed to Intl: plain "en" is read as US English, as the app always formatted it. */
const intlTag = () => (current === "en" ? "en-US" : current);

function numberFormat(options: Intl.NumberFormatOptions): Intl.NumberFormat {
  const id = `${current}|${JSON.stringify(options)}`;
  let f = numberFormats.get(id);
  if (!f) numberFormats.set(id, (f = new Intl.NumberFormat(intlTag(), options)));
  return f;
}

export function formatNumber(n: number, options: Intl.NumberFormatOptions = {}): string {
  return numberFormat(options).format(n);
}

export function formatDate(value: Date | string | number, options: Intl.DateTimeFormatOptions = { dateStyle: "medium" }): string {
  const date = value instanceof Date ? value : new Date(value);
  if (Number.isNaN(date.getTime())) return "—";
  const id = `${current}|${JSON.stringify(options)}`;
  let f = dateFormats.get(id);
  if (!f) dateFormats.set(id, (f = new Intl.DateTimeFormat(intlTag(), options)));
  return f.format(date);
}

export function formatMoney(amount: number, currency = "USD", options: Intl.NumberFormatOptions = {}): string {
  return numberFormat({ style: "currency", currency, ...options }).format(amount);
}

/** "Today", "Yesterday" or "2 days ago" in the current language, capitalised to stand as a label. */
export function formatRelativeDay(daysAgo: number): string {
  const text = new Intl.RelativeTimeFormat(intlTag(), { numeric: "auto" }).format(-daysAgo, "day");
  return text.charAt(0).toLocaleUpperCase(intlTag()) + text.slice(1);
}

const listFormats = new Map<string, Intl.ListFormat>();
/** "a, b and c" in the current language. */
export function formatList(items: readonly string[], type: Intl.ListFormatType = "conjunction"): string {
  const k = `${current}|${type}`;
  let f = listFormats.get(k);
  if (!f) {
    f = new Intl.ListFormat(intlTag(), { type });
    listFormats.set(k, f);
  }
  return f.format(items);
}

// --- Text defined in code ------------------------------------------------------------------------
/** Whether a message exists for `key` in the current locale or in English. */
export function hasMessage(key: string): boolean {
  return lookup(key) !== undefined;
}

/** `t(key)`, or `fallback` (with params filled) when no locale has the key. */
export function tr(key: string, fallback: string, params?: Params): string {
  return hasMessage(key) ? t(key, params) : interpolate(fallback, params);
}

/**
 * Makes string fields of a static object read their text from the catalogue, keyed
 * `<prefix>.<field>`, keeping the English in code as the fallback. Lookup tables
 * (status labels, nav areas) stay plain objects and follow the current locale.
 */
export function localizeFields<T extends object>(target: T, prefix: string, fields: readonly (keyof T & string)[]): T {
  for (const field of fields) {
    const english = (target as Record<string, unknown>)[field];
    if (typeof english !== "string") continue;
    const key = `${prefix}.${field}`;
    Object.defineProperty(target, field, { get: () => tr(key, english), enumerable: true, configurable: true });
  }
  return target;
}

/** `localizeFields` for every entry of a table, keyed `<prefix>.<entry id>.<field>`. */
export function localizeTable<T extends Record<string, object>>(table: T, prefix: string, fields: readonly string[]): T {
  for (const [id, entry] of Object.entries(table)) localizeFields(entry as Record<string, unknown>, `${prefix}.${id}`, fields);
  return table;
}

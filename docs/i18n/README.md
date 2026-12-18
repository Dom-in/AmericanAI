# Translations

AmericanAI's desktop app is translated into English (source), Polish, Swedish, German,
Spanish, French, Ukrainian and Brazilian Portuguese.

> **The translations were machine-made** and then reviewed by a machine reviewer (Polish and
> Swedish in full, the others spot-checked). None has had a native-speaker review yet. If you
> speak one of these languages, corrections are very welcome; see "Fix a translation" below.

- Code: `apps/desktop/src/lib/i18n/index.ts` (`t`, `useT`, `plural`, `setLocale`, formatters)
- Messages: `apps/desktop/src/lib/i18n/locales/<locale>/<namespace>.ts`
- Terms: [GLOSSARY.md](GLOSSARY.md) — use these words so one idea has one name everywhere
- Backend errors: [ERROR_CODES.md](ERROR_CODES.md)

## How messages look

```ts
// locales/pl/common.ts
export default {
  save: "Zapisz",                                   // t("common.save")
  itemsSelected: "Zaznaczono: {count}",             // t("common.itemsSelected", { count })
  items: { one: "{count} element", few: "{count} elementy", many: "{count} elementów", other: "{count} elementu" },
};                                                  // plural("common.items", n)
```

- Keys and `{params}` must match English exactly; the tests check this.
- A count is a plural object. The forms each language needs come from `Intl.PluralRules`:
  English and Swedish `one, other`; Polish and Ukrainian `one, few, many, other`;
  German, Spanish, French, Portuguese `one, other` (French and Spanish may add `many`).
  `zero` is optional in every language.
- Keep labels about as long as English; buttons and column headers have little room.

## Fix a translation

1. Find the text: search `apps/desktop/src/lib/i18n/locales/<locale>/` for the wrong words.
2. Change only the value, never the key. Keep every `{param}`.
3. Check [GLOSSARY.md](GLOSSARY.md); if you change a glossary term, change it in every
   namespace of that locale and update the glossary.
4. From `apps/desktop`, run:
   ```
   pnpm exec vitest run src/lib/i18n
   pnpm exec tsc --noEmit
   ```

## Add a language

1. Add the code and its own name to `Locale` and `LOCALES` in `src/lib/i18n/index.ts`, and
   map browser tags to it in `matchLocale`.
2. Copy `locales/en/` to `locales/<code>/` and translate every value. Give each plural
   message the forms `new Intl.PluralRules("<code>").resolvedOptions().pluralCategories` lists.
3. Add the code's required plural forms to `NEEDED_FORMS` in `src/lib/i18n/i18n.test.ts`.
4. Add a column to [GLOSSARY.md](GLOSSARY.md).
5. Run the two commands above. The tests fail on any missing key, extra key, empty string,
   changed `{param}` or missing plural form.
6. Say in the pull request that the translation is machine-made if it is.

## Find English left in the UI

`pnpm lint:i18n` (from `apps/desktop`) lists user-visible English literals still in `.tsx`
files; `pnpm lint:i18n -- --list` gives file and line.

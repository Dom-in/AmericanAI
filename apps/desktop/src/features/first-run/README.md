# First-run setup

A five-step setup shown the first time AmericanAI opens (mounted by
`FirstRunScreen.tsx`, shown by `App` in place of Home). The getting-started
guide at `/welcome` (`features/onboarding`) is no longer opened on first
launch; it stays as the checklist that continues to a first task and its
review, reachable from Home, Settings and empty states.

1. **Language**: native-name list (one Tab stop, arrow keys move and select).
   Each choice calls `adapter.onLocale(code)` straight away.
2. **Connect your AI**: three cards.
   - **API key**: "Add an API key" (`adapter.addApiKey`) and "Get a free key",
     which embeds `features/free-key-guide` (`FreeKeyGuide`) inline. Its key goes
     to `adapter.saveApiKey(kind, key)`.
   - **Sign in with your account**: only Claude Code and Antigravity, whose
     terms allow launching their unmodified app with the owner's own sign-in
     (`docs/integrations/MUST_SUPPORT.md`). Each shows "Needs the vendor's app",
     its install and sign-in state, a "Get <app>" link to the vendor's install
     page, and, if the adapter has `openVendorSignIn`, a "Sign in with <app>"
     button. AmericanAI never shows its own login form or sees a password.
   - **Local model**: Ollama and LM Studio, as the adapter detects them.
   Next stays off until one option is connected, or the owner ticks "Continue
   without an AI for now" (with the note that companies cannot work without one).
3. **Your first company**: "Start with the company wizard"
   (`adapter.startCompanyWizard`) or "Skip for now".
4. **Optional extras**: Discord presence (on, Basic: no names), Telegram (set up
   later in Settings), automatic update checks (on; only signed releases, only
   installed after the owner clicks). Saved with `adapter.saveExtras` on Next:
   in the app (`FirstRunScreen.tsx`, `extras.ts`, `backend.ts`) Discord goes to
   the presence settings (`presence_settings_set`, only `enabled` changes) and
   the update check to `Preferences.auto_check_updates` (`settings_set`); the
   backend checks once at startup when it is on. A choice an older build kept
   in local storage is moved to the backend once (`migrateFirstRunExtras`).
5. **Done**: a summary; "Finish" calls `adapter.finish(result)`.

What counts as connected: at least one API key; a sign-in vendor whose app is
`installed` and `signedIn === true`; a local runtime that is `running` with at
least one model.

## Files

| File | What |
| --- | --- |
| `types.ts` | `FirstRunAdapter`, `Connections`, `Extras`, `FirstRunResult`, state |
| `strings.ts` | every visible string (English), `DEFAULT_LOCALES`, `SIGN_IN_VENDORS` |
| `logic.ts` | reducer, `canAdvance`, connection counting, `pickLocale`, `result`, `summaryRows` |
| `FirstRun.tsx` | the component |
| `LanguageChoice.tsx` | the language list, shared with the getting-started guide (`features/onboarding/LanguageStep.tsx`) |
| `locale.ts` | `appLocaleAdapter()`: the app's languages and an `onLocale` that resolves once i18n has switched |
| `first-run.css` | styles, design tokens only |
| `*.test.ts` | logic and static-render tests |

## Wiring

```tsx
import { FirstRun } from "@/features/first-run/FirstRun";
import { appLocaleAdapter } from "@/features/first-run/locale";

<FirstRun
  adapter={{
    ...appLocaleAdapter(),                 // locales, currentLocale, onLocale (awaits i18n setLocale)
    getConnections: async () => ({
      apiKeys: (await api.listAccounts()).filter((a) => a.has_key).length,
      signIn: await api.runtimeStatus(),   // [{ vendor, install, signedIn }] for claude_code, antigravity
      local: await api.detectLocal(),      // [{ runtime: "ollama" | "lm_studio", running, models }]
    }),
    addApiKey: () => openAccountDialog(),  // resolve when the dialog closes
    saveApiKey: async (kind, key) => {     // as in free-key-guide/README.md
      const p = findProvider(FREE_KEY_PROVIDERS, kind)!;
      await api.addAccount(newAccountFor(p, key));
    },
    openExternal: (url) => openUrl(url),
    openVendorSignIn: (vendor) => api.openVendorLogin(vendor), // optional: opens the vendor's own sign-in
    startCompanyWizard: () => openCompanyWizard(),
    saveExtras: async ({ discordPresence, autoCheckUpdates }) => {
      await api.setPresence({ ...DEFAULT_SETTINGS, enabled: discordPresence }); // discord-presence/logic.ts
      await api.setAutoUpdateCheck(autoCheckUpdates);
    },
    finish: (result) => { markFirstRunDone(result); navigate("/"); },
  }}
/>
```

The `api.*` names above are placeholders: use the existing commands, or add
them. The flow never calls `invoke()` itself.

- `getConnections` is called on entering Connect, on "Check again", and after
  each add/sign-in action. Throwing shows a message; the owner can retry.
- `saveApiKey`, `saveExtras`, `startCompanyWizard` and `onLocale` should throw
  on failure; the message is shown in an alert region.
- Shown on first launch when there is no company; the old guide's first-launch
  redirect was removed so the two never both appear.

## Translation

All strings are in `strings.ts` as one object `S`, ready to move into an i18n
namespace `firstRun` (`src/lib/i18n/locales/<locale>/firstRun.ts`). Functions
there map to messages with `{param}` placeholders; the count strings map to
plural messages. Vendor facts in `SIGN_IN_VENDORS` must stay in step with
`docs/integrations/MUST_SUPPORT.md`, and a paid plan is never called free.

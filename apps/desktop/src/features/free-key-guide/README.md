# Free-key guide

"Get a free key": for owners who have an account with a vendor but no API key.
For vendors whose keys cost nothing to create, it walks them through it:

1. **Choose a vendor** from the sourced list in `data.ts`.
2. **Create the key**: opens the vendor's own key page in the browser and shows
   the free-tier limits (labelled "May change"), how the vendor uses the data,
   any catch, and the source with its checked date. "Next" stays off until the
   owner ticks "I have read the limits and how my data is used".
3. **Paste the key**: an uncontrolled password field, read once at submit and
   cleared at the same moment (as in provider-dashboard's `AccountDialog`). The
   key goes to `adapter.onKeyReady(kind, key)` and is never kept in React state,
   logged or shown again.

The owner signs in on the vendor's own site. AmericanAI never sees a password.

## Files

| File | What |
| --- | --- |
| `types.ts` | `FreeKeyProvider`, `FreeKeyGuideAdapter`, guide state |
| `data.ts` | `FREE_KEY_PROVIDERS`, copied from sourced docs only |
| `logic.ts` | step reducer, key checks, `newAccountFor`, `entryProblems` |
| `FreeKeyGuide.tsx` | the component |
| `free-key-guide.css` | styles, design tokens only |
| `*.test.ts` | logic and static-render tests |

## Wiring (Agents tab)

The guide does not talk to the backend. The Agents tab passes an adapter:

```tsx
import { FreeKeyGuide } from "@/features/free-key-guide/FreeKeyGuide";
import { FREE_KEY_PROVIDERS } from "@/features/free-key-guide/data";
import { findProvider, newAccountFor } from "@/features/free-key-guide/logic";
// openUrl: the app's way to open a link in the browser. No opener package is in
// package.json yet; a Tauri command or @tauri-apps/plugin-opener would provide it.

<Dialog open onClose={close} title="Get a free key">
  <FreeKeyGuide
    initialProvider={kind /* optional, e.g. from a provider card */}
    onClose={close}
    adapter={{
      openExternal: (url) => openUrl(url),
      onKeyReady: async (kind, key) => {
        const p = findProvider(FREE_KEY_PROVIDERS, kind)!;
        const account = await api.addAccount(newAccountFor(p, key)); // ProviderDashboardApi.addAccount
        onSaved(account, true);
      },
    }}
  />
</Dialog>
```

- `features/accounts/FreeKeyDialog.tsx` (Connect an AI) is the mounted example; it passes `bare`, since the
  dialog already shows the title.
- `onKeyReady` should throw on failure; the guide shows the message and lets
  the owner paste again. Do not keep the key after the call.
- `newAccountFor` fills only fields the gateway stores (`NewAccount` in
  `provider-dashboard/types.ts`): no cap, group or priority is invented.
- Suggested entry points: a "Get a free key" button in the Agents tab header,
  and on a provider card whose `kind` is in `FREE_KEY_PROVIDERS` and that has no
  API-key connection yet.

## Adding a vendor

Only from a sourced doc: `docs/integrations/MUST_SUPPORT.md` ("Free keys") or a
provider sheet in `docs/integrations/providers/`. Each entry needs the gateway
`ProviderKind`, a create-key URL, a free-tier summary, a data-use note, the
source URL, the repo doc and the checked date. A paid service is never listed;
never call a free tier permanent. The `data` tests check every entry with
`entryProblems`.

# AmericanAI → RivoBot

The app was called AmericanAI up to 0.1.4 and is RivoBot from 0.1.5.

## Renaming a branch

Branches started before the rename still say AmericanAI. After merging one, run:

```
python tools/rebrand/rivobot.py          # change the files and print what stays, with reasons
python tools/rebrand/rivobot.py --check  # change nothing; exit 1 if something would change
```

A second run changes nothing. The test `apps/desktop/src/lib/i18n/brand.test.ts` fails when a
text in any language names AmericanAI (only `about.formerly` may).

The script replaces "AmericanAI" and "American AI", plus the wordmark drawn in two weights, and
fixes what a plain swap breaks: English "an AmericanAI" → "a RivoBot", French "d'AmericanAI" →
"de RivoBot", Swedish "AmericanAI:s" → "RivoBots". It cannot fix gender agreement: a new Polish
text such as "AmericanAI zostało" becomes "RivoBot zostało" and needs "RivoBot został" by hand
(also uk, es, pt-BR: RivoBot is masculine).

To keep a line, write `rebrand:keep: <reason>` in a comment on it. A line naming both RivoBot and
AmericanAI is kept as a deliberate mention.

## What keeps the old name, and why

| What | Why |
|---|---|
| Identifier `com.americanai.desktop` | It names the data folder (`%APPDATA%\com.americanai.desktop`) and the WebView data. Keeping it means no data moves; it shows only in that folder path. |
| `americanai.db`, `americanai.*.log`, `americanai.exe`, `AMERICANAI_*` variables, `americanai.*` package ids and storage keys | Identifiers in stored data, settings, CI secrets and published packages, not the shown name. |
| Credential store services `AmericanAI` and `AmericanAI Bridge Node` | Saved API keys and the bridge device key are filed there. Windows Credential Manager cannot list an app's entries reliably to move them, and a failed move would lose keys. Visible only inside Credential Manager. |
| Single-instance event `Local\AmericanAI.show.*` | Old and new copies must find each other; both use the same data folder. |
| Robots token `AmericanAI-Research` | Still obeyed when a site names it (the app now sends `RivoBot-Research`). |
| Publishers `AmericanAI`, `American AI`, `Learned in AmericanAI` | Still treated as first-party or as the app's own learned skills, as data from 0.1.4 says. |
| `marketplace/skills/**` (`author: AmericanAI`) | Published skills are pinned by SHA-256; changing a word needs a new version of each skill. |
| Migrations, `fixtures/`, CHANGELOG entries and release notes before 0.1.5 | History and old data. |

## Updating 0.1.4 to 0.1.5

The NSIS installer names its uninstall entry, folder and shortcuts after the product name, so
RivoBot would install next to AmericanAI. `apps/desktop/src-tauri/windows/installer-hooks.nsh` runs
the old uninstaller silently after RivoBot is installed, without `/DELETEAPPDATA`, so the shared
data folder is kept. That uninstaller deletes the AmericanAI shortcuts, and the in-app updater
(`/UPDATE`) only updates shortcuts that already exist, so the hook then creates `RivoBot.lnk` in
the Start menu, and on the desktop if there was an old one there. Check it with
`tools/rebrand/test-installer-hooks.ps1` (needs `makensis.exe`; it uses a made-up program name and
test folders, never the real program, Start menu or desktop).

## For the owner

- Discord Rich Presence shows the image uploaded under the key `americanai_logo` and the
  Discord application's own name: upload the RivoBot icon there and rename the application in the
  Discord Developer Portal.
- Telegram and Discord bots keep the names given to them.

# AmericasM Expert

Teaches an AI employee to work on AmericasM (Lua 5.4 API, natives, events,
`resource.toml`, WebView2 NUI, server administration, FiveM migration) from the
live official documentation, `https://americasm.tech/llms-full.txt`, instead of
from memory. The documentation is not bundled: the employee fetches it at run
time, so answers follow the current release.

## What the employee needs

| Need | Tool | Granted by |
|---|---|---|
| Version check and small pages | `http.fetch` (or `web.fetch` for pages under 60,000 characters) | the role's `http.fetch` / `web.fetch` grant |
| Download to the workspace cache | `shell.run` with `curl.exe -o` or `Invoke-WebRequest -OutFile` | `shell.run`; the command may wait for a person's approval |
| Search and read the cache | `fs.search`, `fs.read`, `fs.write` (for `fetched.txt`) | file tools |
| Work on Vonsek/AmericasM | git tools, `build.cargo` | the role's git and build grants |

Hosts it expects to use: `americasm.tech`, and `github.com` read-only, as named
in `metadata.network-hosts`.

## Known gaps

- **The host list is not enforced for official skills.** It tells the owner what
  to expect. The employee's own role, company and web rules decide what it can
  reach. The skill declares no `allowed-tools`; the tools come from the role.
- **No "download to file" tool.** `http.fetch` returns the body to the model
  (up to 1 MiB, no byte ranges) and `web.fetch` caps at 60,000 characters with
  no offset. Caching the 320 KB file therefore needs `shell.run`. Without it the
  skill falls back to fetching single pages (`/ai-docs/<page>.md`) per task.
- **Named natives** (2,100+) are only in `americasm-api.json` (about 1.2 MB),
  which is over the `http.fetch` cap; without a shell download the employee
  cannot check a named native and is told to say so.
- `aai-researchkit` adds a research notebook, not a fetch tool, so it does not
  close these gaps.

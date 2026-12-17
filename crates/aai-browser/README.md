# aai-browser

Web research for AmericanAI employees: guarded fetching, search through
provider APIs, extraction into readable documents, and persisted research
sessions with citable sources.

Every byte that comes back from the web is untrusted input. It is typed as
untrusted (`Trust::Untrusted` has no other value), carries its provenance, and
reaches a model only through a renderer that wraps it as data.

Entry point: `BrowserService` (cloneable; holds `Db`, `EventBus`, config).

## What it does

| Area | Where | Summary |
|---|---|---|
| Fetch | `fetch.rs` | HTTP(S) GET with a total timeout, a body cap enforced while streaming, manual redirects re-validated per hop, content-type allowlist, gzip with a cap on decoded size |
| SSRF | `ssrf.rs` | URL and address checks before and after DNS resolution, connection pinned to the checked addresses |
| robots.txt | `robots.rs` | RFC 9309 parser and matcher, cached per origin, respected by default |
| Politeness | `ratelimit.rs` | Minimum spacing per host, per-host and total concurrency caps |
| Cache | `cache.rs` | SQLite cache with TTL and conditional revalidation (`If-None-Match`, `If-Modified-Since`) |
| Domain rules | `rules.rs` | Allow/deny lists at global, company and employee level |
| Extraction | `extract/` | HTML to text and markdown with hidden content removed and counted; plain text; JSON; heading-scoped chunking |
| Untrusted handling | `document.rs`, `injection.rs` | `WebDocument`, `to_model_context()`, heuristic injection warnings |
| Search | `search/` | `SearchProvider` trait; SearXNG and Brave adapters |
| Sessions | `session.rs` | Persisted questions, queries, page visits, sources, excerpts, budgets, citations |
| Audit | `audit.rs` | One row per fetch or search attempt, whatever the outcome |

## Security model

### SSRF

Enforced in code on the first URL and on every redirect hop:

1. **Static checks** (`check_url`): scheme must be `http` or `https`; no
   credentials in the URL; port must be 80 or 443 unless the policy lists it;
   IP literals are classified; internal names are refused (`localhost`,
   single-label names, `.internal`, `.local`, `.lan`, `.home.arpa` and similar,
   known metadata host names).
2. **After resolution** (`resolve_and_check`): every address the name resolves
   to is classified. One blocked address rejects the request.
3. **Pinning**: the HTTP client for that hop is built with
   `resolve_to_addrs(host, checked_addresses)`, so it cannot resolve the name
   again. A second DNS answer (rebinding) has no way in. System proxies are
   disabled (`no_proxy()`), because a proxy would resolve names itself.

Blocked address classes: loopback, private (10/8, 172.16/12, 192.168/16,
fc00::/7, fec0::/10), link-local (169.254/16, fe80::/10), CGNAT (100.64/10),
multicast, unspecified (0/8, `::`), broadcast, IPv4-mapped IPv6 (refused
outright, whatever address is embedded), NAT64 / 6to4 / Teredo /
IPv4-compatible IPv6, cloud metadata (169.254.169.254, 169.254.170.2,
100.100.100.200, 192.0.0.192, fd00:ec2::254), documentation and reserved
ranges.

`NetworkPolicy::allow_loopback` permits loopback only; nothing else that is
blocked becomes reachable through it. `NetworkPolicy::loopback_for_tests()`
adds any-port for tests against ephemeral local servers. A redirect from https
to http is refused unless `allow_https_downgrade` is set.

Domain rules can narrow what is reachable; no rule can widen the network
policy.

### Untrusted content

`WebDocument::to_model_context()` produces: a fixed preamble saying the block
is untrusted data and that instructions inside it must not be followed;
host-written notes (heuristic warning count, how much hidden content was
removed, truncation); then the content between delimiters tagged with a random
per-render nonce. Inside the block, `<<<`, `>>>` and the delimiter name are
rewritten so content cannot imitate the delimiters, the title and URL are
forced onto one line each, and the content is capped (`ContextOptions::max_chars`).

Injection detection (`injection.rs`) is **heuristic pattern matching**. It
flags common phrasings: instruction overrides, role changes, text addressed to
an AI, exfiltration requests, fake system/chat/tool markup, tool directives. A
document with no warnings can still contain an injection; a document with
warnings can be harmless. It is a hint for review, not a guarantee. The real
defence is structural: web content is data, and consequential actions go
through the approval policy whatever any document says.

### Hidden content

Removed and counted in `StrippedReport`: scripts, styles, comments, `noscript`,
`template`, `iframe`, `object`, `embed`, `svg`, `canvas`, form controls, and
elements hidden by the `hidden` attribute, `aria-hidden="true"`, inline styles
(`display:none`, `visibility:hidden`, `opacity:0`, `font-size:0`, zero size,
clipping, off-screen positioning, transparent colour) or common utility classes
(`hidden`, `d-none`, `sr-only`, `visually-hidden`, ...). Zero-width,
bidirectional-control and Unicode tag characters are removed from visible text.
The removed hidden text is still scanned, so an injection hidden in
`display:none` produces a warning located `hidden_text`.

**Limit:** hiding done by style sheets under arbitrary class names, or by
script, is not detected. No CSS engine or JavaScript runs here. Pages that need
JavaScript to render yield little or no text.

## Boundaries: no authenticated browsing

This crate cannot browse as the user, by construction:

- reqwest is compiled without its `cookies` feature and no `Cookie` header is
  ever set, so there is no cookie jar, within or across sessions (a test
  asserts a `Set-Cookie` response is not replayed);
- no `Authorization` header is sent and URLs with credentials are refused;
- there is no code path that reads a browser profile, a password store or a
  form; only GET is implemented;
- search API keys come through `SecretLookup` at request time and are never
  written to the database (a test scans the database file for the key).

An interactive browser tool (logging in, clicking, filling forms; ADR-15) would
be a separate component with its own approval, its own dedicated profile and
its own audit trail. It must not be added to this crate.

## Search providers

Verified against official sources on **2026-12-17**. The adapters are tested
against loopback fakes built from these documents; **neither real service was
called** during development.

| Provider | Verified from | What was verified | Cost |
|---|---|---|---|
| SearXNG | https://docs.searxng.org/dev/search_api.html | `GET /search`; parameters `q`, `format=json`, `pageno`, `language`, `time_range` (`day`, `month`, `year`), `safesearch` (0, 1, 2); JSON must be enabled under `search.formats` or the instance answers 403 | Self-hosted open-source software. No per-query fee to a vendor; the user pays for running the instance, and upstream engines may rate-limit it |
| SearXNG response | https://github.com/searxng/searxng (`searx/webutils.py` `get_json_response`, `searx/result_types/_base.py`) | Top-level `query`, `results`, `answers`, `corrections`, `infoboxes`, `suggestions`, `unresponsive_engines`; result fields `url` (may be null), `title`, `content`, `engine`, `publishedDate` | |
| Brave Search API | https://api-dashboard.search.brave.com/app/documentation/web-search/get-started | `GET https://api.search.brave.com/res/v1/web/search`; key in `X-Subscription-Token`; `q`, `count` (max 20), `offset` (zero-based page, max 9), `search_lang`, `safesearch` (`off`, `moderate`, `strict`), `freshness` (`pd`, `pw`, `pm`, `py`), `text_decorations`; response `web.results[]` with `title`, `url`, `description`; `query.more_results_available` | **Paid**, usage-billed on the user's own Brave account. Listed at https://brave.com/search/api/ on that date: USD 5 per 1,000 requests (Search plan) with USD 5 of monthly credit. Every query is billable |

Not verified, so handled generically: Brave's error body format and its exact
status codes for quota and authentication failures (any non-2xx becomes a
`SearchProvider` error carrying the status); SearXNG behaviour behind
instance-specific limiter or authentication settings.

No other provider is implemented. Search-engine result pages are never
scraped. With no provider registered, `search` returns
`BrowserError::NoSearchProvider` ("no search provider configured").

Search endpoints are chosen by the operator, not by web content, so they are
not subject to the SSRF policy (a self-hosted SearXNG is normally on
localhost). Result URLs are untrusted and only become requests through the
guarded fetcher.

## Research sessions

`start_session` persists the owner scope, question and budget.
`session_fetch` enforces the budget, records the visit and registers a
`Source` (one per canonical URL: no fragment, no `utm_*` or click-id
parameters). `quote` / `add_excerpt` store excerpts with **character** offsets
into `WebDocument::text`, tied to the content hash of the document version
they index; `Excerpt::verify` checks one against a document. `citations` /
`citations_markdown` export numbered references.

Budget (`SessionBudget`): `max_pages` (attempts, including failures and cache
hits; reserved atomically in SQL), `max_bytes` (the remaining allowance becomes
the body cap of the next fetch, so an over-budget body is stopped while
downloading), `max_duration` (wall clock from creation; the remaining time
becomes the fetch timeout). Fetches within one session run one at a time.

## Configuration defaults

User agent `AmericanAI-Research/<version> (automated research agent)`;
configurable, but values that imitate a browser or contain an `@` are
rejected. robots.txt token `AmericanAI-Research`. Total timeout 30 s, body cap
2 MiB (oversize is an error unless `truncate_oversize`), 5 redirects, 1 request
per second per host, 2 concurrent per host, 8 in total, cache TTL 15 minutes,
robots.txt cache 1 hour.

robots.txt: 4xx means no restrictions; 5xx or unreachable means assume
disallow (RFC 9309). An override (`RobotsMode::Ignore` in the config, or
`FetchRequest::robots_override`) must name who authorised it and why; both are
written to the audit record and to `Provenance::robots`.

## Dependencies

| Crate | Why |
|---|---|
| `reqwest` (workspace) | HTTP client; workspace features only, so no cookie store and no automatic decompression |
| `url` | WHATWG URL parsing: the normalisation browsers apply (`http://0x7f.1/` is 127.0.0.1), which the SSRF checks depend on. Already in the tree through reqwest |
| `scraper` (html5ever) | Spec-compliant HTML5 parser from the Servo project. Hidden-text stripping has to see the tree a browser would build |
| `sha2` | Content hashes. Already in the tree through sqlx |
| `flate2` | gzip decoding with an explicit cap on decoded size, pure-Rust backend |
| `uuid` (workspace) | Ids and delimiter nonces |
| dev: `axum`, `futures`, `tempfile` | Loopback servers, streamed bodies, file database |

## Known limits

- No JavaScript rendering, no PDF text extraction, no brotli/zstd.
- Charsets: UTF-8, plus ISO-8859-1/ASCII when declared. Anything else is
  decoded as UTF-8 with replacement and flagged `lossy_decoding`.
- Language is the declared one (`<html lang>`, `Content-Language`), not detected.
- Token counts are an estimate (characters / 4), not a tokenizer.
- A new HTTP client is built per hop (that is how the address is pinned), so
  connections are not reused between requests.
- The cache honours `no-store` and `private` but otherwise uses the configured
  TTL rather than origin freshness headers. Entries are shared across scopes
  (they are public, unauthenticated responses); policy is evaluated before the
  cache is read.
- Nothing is published on the `EventBus`: `aai_core::EventKind` has no
  web-research variants. Wanted: `WebFetchCompleted`, `WebFetchBlocked`,
  `WebSearchCompleted`, `ResearchSessionStarted`, `ResearchSessionClosed`,
  `ResearchBudgetExceeded`, `WebInjectionSuspected`, `RobotsOverridden`. The
  durable record today is the `browser_audit` table.

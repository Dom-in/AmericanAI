# Marketplace apps: where each entry comes from

The Apps tab lists `crates/aai-app/data/apps.json`. This page records, for
every entry, how it signs in and the publisher's page its address, sign-in
kind and limits were read from. They were read on **2026-12-20**. The ten
older entries (GitHub to Telegram, and Slack) were read on 2026-12-19; on
2026-12-20 only their links, addresses and pinned versions were checked again. A test in `catalogue_tests.rs` fails when an app
is missing here.

**No app was connected for real.** No account was made and no key was used.
For hosted servers the address was called once without any key: it answered as
an MCP server, or asked for a sign-in. For local programs the pinned version
was looked up in the npm or PyPI registry; the programs were not started.

## Can be connected now (75)

| Id | Name | What it needs | Read on |
|---|---|---|---|
| `github` | GitHub | GitHub personal access token | https://github.com/github/github-mcp-server/blob/main/docs/remote-server.md |
| `forgejo` | Forgejo | Built in; a Forgejo personal access token and the server's address (read on 2026-12-22) | https://forgejo.org/docs/latest/user/api-usage/ |
| `linear` | Linear | Linear API key | https://linear.app/docs/mcp |
| `notion` | Notion | Runs here with npx; Notion internal integration token | https://github.com/makenotion/notion-mcp-server#installation |
| `trello` | Trello | Runs here with npx; Trello API key and Trello token | https://github.com/delorenj/mcp-server-trello#readme |
| `atlassian` | Jira and Confluence | Atlassian service account API key | https://support.atlassian.com/atlassian-rovo-mcp-server/docs/configuring-authentication-via-api-token/ |
| `stripe` | Stripe | Stripe agent API key | https://docs.stripe.com/mcp |
| `grafana` | Grafana | Runs here with uvx; Grafana address and Grafana service account token | https://github.com/grafana/mcp-grafana#readme |
| `playwright` | Playwright browser | Runs here with npx; no key | https://github.com/microsoft/playwright-mcp#readme |
| `telegram` | Telegram (phone link) | Built in | https://github.com/Dom-in/AmericanAI/tree/main/crates/aai-ownerlink |
| `discord-updates` | GitHub updates in Discord | Built in; webhook address of a channel | https://docs.discord.com/developers/resources/webhook |
| `discord-bot` | Discord bot | Built in; a bot token from your own Discord app | https://docs.discord.com/developers/quick-start/getting-started |
| `microsoft-learn` | Microsoft Learn docs | No key | https://github.com/MicrosoftDocs/mcp |
| `deepwiki` | DeepWiki | No key | https://docs.devin.ai/work-with-devin/deepwiki-mcp |
| `cloudflare-docs` | Cloudflare docs | No key | https://github.com/cloudflare/mcp-server-cloudflare |
| `aws-knowledge` | AWS Knowledge | No key | https://github.com/awslabs/mcp/tree/main/src/aws-knowledge-mcp-server |
| `context7` | Context7 | No key | https://github.com/upstash/context7 |
| `exa` | Exa web search | No key | https://github.com/exa-labs/exa-mcp-server |
| `astro-docs` | Astro docs | No key | https://docs.astro.build/en/guides/build-with-ai/ |
| `svelte-docs` | Svelte docs | No key | https://svelte.dev/docs/ai/remote-setup |
| `nuxt-docs` | Nuxt docs | No key | https://nuxt.com/docs/4.x/guide/ai/mcp |
| `openai-docs` | OpenAI developer docs | No key | https://developers.openai.com/learn/docs-mcp |
| `grep-code-search` | Grep code search | No key | https://vercel.com/blog/grep-a-million-github-repositories-via-mcp |
| `wikidata` | Wikidata | No key | https://www.wikidata.org/wiki/Wikidata:MCP |
| `data-gouv-fr` | data.gouv.fr | No key | https://github.com/datagouv/datagouv-mcp |
| `kiwi-flights` | Kiwi.com flight search | No key | https://www.kiwi.com/stories/kiwi-mcp-connector/ |
| `chrome-devtools` | Chrome DevTools | Runs here with npx; no key | https://github.com/ChromeDevTools/chrome-devtools-mcp |
| `web-fetch` | Web page reader | Runs here with uvx; no key | https://github.com/modelcontextprotocol/servers/tree/main/src/fetch |
| `time` | Time and time zones | Runs here with uvx; no key | https://github.com/modelcontextprotocol/servers/tree/main/src/time |
| `markitdown` | MarkItDown | Runs here with uvx; no key | https://github.com/microsoft/markitdown/tree/main/packages/markitdown-mcp |
| `shopify-dev` | Shopify developer docs | Runs here with npx; no key | https://shopify.dev/docs/api/ai-toolkit |
| `cloudflare` | Cloudflare | Cloudflare API token | https://github.com/cloudflare/mcp |
| `hugging-face` | Hugging Face | Hugging Face access token | https://huggingface.co/docs/hub/agents-mcp |
| `supabase` | Supabase | Supabase personal access token | https://supabase.com/docs/guides/ai-tools/mcp |
| `neon` | Neon | Neon API key | https://github.com/neondatabase/mcp-server-neon |
| `motherduck` | MotherDuck | MotherDuck access token | https://motherduck.com/docs/sql-reference/mcp/ |
| `render` | Render | Render API key | https://render.com/docs/mcp-server |
| `digitalocean` | DigitalOcean | DigitalOcean API token | https://docs.digitalocean.com/reference/mcp/configure-mcp/ |
| `posthog` | PostHog | PostHog personal API key | https://posthog.com/docs/model-context-protocol |
| `postman` | Postman | Postman API key | https://github.com/postmanlabs/postman-mcp-server |
| `apify` | Apify | Apify API token | https://docs.apify.com/mcp |
| `firecrawl` | Firecrawl | Firecrawl API key | https://github.com/firecrawl/firecrawl-mcp-server |
| `tavily` | Tavily | Tavily API key | https://github.com/tavily-ai/tavily-mcp |
| `perplexity` | Perplexity | Perplexity API key | https://github.com/perplexityai/modelcontextprotocol |
| `jina` | Jina AI | Jina API key | https://github.com/jina-ai/MCP |
| `fireflies` | Fireflies | Fireflies API key | https://docs.fireflies.ai/getting-started/mcp-configuration |
| `resend` | Resend | Resend API key | https://github.com/resend/resend-mcp |
| `sanity` | Sanity | Sanity API token | https://www.sanity.io/docs/ai/mcp-server |
| `polar` | Polar | Polar organization access token | https://polar.sh/docs/integrate/mcp |
| `tally` | Tally | Tally API key | https://developers.tally.so/api-reference/mcp |
| `raindrop` | Raindrop.io | Raindrop.io access token | https://developer.raindrop.io/mcp/mcp |
| `consensus` | Consensus | Consensus API key | https://docs.consensus.app/consensus-mcp |
| `langfuse` | Langfuse (EU cloud) | Langfuse secret key | https://langfuse.com/docs/api-and-data-platform/features/mcp-server |
| `buildkite` | Buildkite | Buildkite API access token | https://buildkite.com/docs/apis/mcp-server |
| `telnyx` | Telnyx | Telnyx API key | https://developers.telnyx.com/docs/development/mcp/remote-mcp |
| `honeycomb` | Honeycomb | Honeycomb management key | https://docs.honeycomb.io/integrations/mcp/configuration-guide |
| `intercom` | Intercom | Intercom access token | https://developers.intercom.com/docs/guides/mcp |
| `brevo` | Brevo | Brevo MCP key | https://developers.brevo.com/docs/mcp-protocol |
| `linkup` | Linkup | Linkup API key | https://docs.linkup.so/pages/integrations/mcp/mcp |
| `circleci` | CircleCI | CircleCI personal API token | https://circleci.com/docs/guides/toolkit/connecting-to-the-circleci-mcp-server/ |
| `upstash` | Upstash | Upstash e-mail and API key | https://upstash.com/docs/agent-resources/mcp |
| `gitlab` | GitLab.com | GitLab fine-grained personal access token | https://docs.gitlab.com/user/model_context_protocol/mcp_server/ |
| `zapier` | Zapier | Zapier connection token | https://docs.zapier.com/mcp/overview/how-connections-work |
| `sentry` | Sentry | Runs here with npx; Sentry user auth token | https://github.com/getsentry/sentry-mcp |
| `heroku` | Heroku | Runs here with npx; Heroku API key | https://github.com/heroku/heroku-mcp-server |
| `brave-search` | Brave Search | Runs here with npx; Brave Search API key | https://github.com/brave/brave-search-mcp-server |
| `deepl` | DeepL | Runs here with npx; DeepL API key | https://github.com/DeepL/deepl-mcp-server |
| `pinecone` | Pinecone | Runs here with npx; Pinecone API key | https://github.com/pinecone-io/pinecone-mcp |
| `mailgun` | Mailgun | Runs here with npx; Mailgun API key | https://github.com/mailgun/mailgun-mcp-server |
| `bright-data` | Bright Data | Runs here with npx; Bright Data API token | https://github.com/brightdata/brightdata-mcp |
| `xero` | Xero | Runs here with npx; Xero client ID and Xero client secret | https://github.com/XeroAPI/xero-mcp-server |
| `mongodb` | MongoDB | Runs here with npx; MongoDB connection string | https://github.com/mongodb-js/mongodb-mcp-server |
| `monday` | monday.com | Runs here with npx; monday.com personal API token | https://github.com/mondaycom/mcp |
| `qdrant` | Qdrant | Runs here with uvx; Qdrant address and Qdrant API key | https://github.com/qdrant/mcp-server-qdrant |
| `datadog` | Datadog | Datadog personal access token | https://docs.datadoghq.com/mcp_server/setup/ |

## Listed, but cannot be connected yet (39)

These only sign in with the browser. The Apps tab shows them without a
Connect button (`auth: oauth`). "Own app needed" means the service does not
let AmericanAI register itself: the owner has to register an app there first.

| Id | Name | What it needs | Read on |
|---|---|---|---|
| `slack` | Slack | Browser sign-in | https://docs.slack.dev/ai/mcp-server/ |
| `ahrefs` | Ahrefs | Browser sign-in | https://docs.ahrefs.com/en/mcp/docs/introduction |
| `airtable` | Airtable | Browser sign-in | https://support.airtable.com/docs/using-the-airtable-mcp-server |
| `amplitude` | Amplitude | Browser sign-in | https://amplitude.com/docs/amplitude-ai/amplitude-mcp |
| `asana` | Asana | Browser sign-in; own app needed | https://developers.asana.com/docs/using-asanas-mcp-server |
| `attio` | Attio | Browser sign-in | https://docs.attio.com/mcp/overview |
| `cal-com` | Cal.com | Browser sign-in | https://cal.com/docs/mcp-server |
| `calendly` | Calendly | Browser sign-in | https://developer.calendly.com/docs/mcp/calendly-mcp-server |
| `clickhouse` | ClickHouse Cloud | Browser sign-in | https://clickhouse.com/docs/products/cloud/features/ai-ml/mcp/remote-mcp |
| `clickup` | ClickUp | Browser sign-in | https://developer.clickup.com/docs/connect-an-ai-assistant-to-clickups-mcp-server |
| `close` | Close | Browser sign-in | https://help.close.com/integrations/close-mcp-server |
| `customer-io` | Customer.io | Browser sign-in | https://docs.customer.io/ai/mcp/get-started/ |
| `expo` | Expo | Browser sign-in | https://docs.expo.dev/mcp/ |
| `gmail` | Gmail | Browser sign-in; own app needed | https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server |
| `google-calendar` | Google Calendar | Browser sign-in; own app needed | https://developers.google.com/workspace/calendar/api/guides/configure-mcp-server |
| `google-drive` | Google Drive | Browser sign-in; own app needed | https://developers.google.com/workspace/drive/api/guides/configure-mcp-server |
| `granola` | Granola | Browser sign-in | https://docs.granola.ai/help-center/sharing/integrations/mcp |
| `hubspot` | HubSpot | Browser sign-in; own app needed | https://developers.hubspot.com/docs/apps/developer-platform/build-apps/integrate-with-the-remote-hubspot-mcp-server |
| `jotform` | Jotform | Browser sign-in | https://www.jotform.com/developers/mcp/ |
| `launchdarkly` | LaunchDarkly | Browser sign-in | https://launchdarkly.com/docs/home/getting-started/mcp-hosted |
| `lucid` | Lucid | Browser sign-in | https://help.lucid.co/hc/en-us/articles/42578801807508-Integrate-Lucid-with-AI-tools-using-the-Lucid-MCP-server |
| `mailerlite` | MailerLite | Browser sign-in | https://developers.mailerlite.com/mcp |
| `make` | Make | Browser sign-in | https://developers.make.com/mcp-server |
| `mapbox` | Mapbox | Browser sign-in | https://docs.mapbox.com/location-ai/mcp-servers/mcp-server/ |
| `mercury` | Mercury | Browser sign-in | https://docs.mercury.com/docs/what-is-mercury-mcp |
| `miro` | Miro | Browser sign-in | https://developers.miro.com/docs/miro-mcp |
| `mixpanel` | Mixpanel | Browser sign-in | https://docs.mixpanel.com/docs/mcp |
| `netlify` | Netlify | Browser sign-in | https://docs.netlify.com/build/build-with-ai/agent-setup-guides/agent-setup-overview/ |
| `plain` | Plain | Browser sign-in | https://plain.com/docs/integrations/mcp-server |
| `planetscale` | PlanetScale | Browser sign-in | https://planetscale.com/docs/mcp-server |
| `prisma` | Prisma | Browser sign-in | https://www.prisma.io/docs/ai/tools/mcp-server |
| `railway` | Railway | Browser sign-in | https://docs.railway.com/ai/mcp-server |
| `readwise` | Readwise | Browser sign-in | https://docs.readwise.io/tools/mcp |
| `square` | Square | Browser sign-in | https://developer.squareup.com/docs/mcp |
| `todoist` | Todoist | Browser sign-in | https://github.com/Doist/todoist-mcp |
| `typeform` | Typeform | Browser sign-in | https://www.typeform.com/developers/mcp/ |
| `webflow` | Webflow | Browser sign-in | https://developers.webflow.com/mcp/reference/getting-started |
| `wix` | Wix | Browser sign-in | https://dev.wix.com/docs/sdk/articles/use-the-wix-mcp/about-the-wix-mcp |
| `wordpress-com` | WordPress.com | Browser sign-in | https://wordpress.com/support/mcp/mcp-server/ |

## Left out, and why

| Service | Why |
|---|---|
| Vercel (account) | Only accepts apps it has reviewed, or ones that identify themselves by a web address, which AmericanAI does not do |
| Figma | Its page only speaks of clients on Figma's own list |
| Dropbox | Lets only a fixed list of apps register |
| Gamma | Return addresses must be arranged with Gamma first |
| ElevenLabs | Offers no app registration; its local server is no longer maintained |
| Canva | The server address is not on a page that could be read |
| PayPal | The documented address answered "not found" |
| Stack Overflow | Publishes no sign-in details an app can discover |
| Excalidraw | Its tools draw inside the chat window of other apps, which AmericanAI does not do |
| Contentful | Needs a space id, and the form only takes web addresses as plain settings |
| Google Maps, Google developer documentation | Not added: a key in a header of its own is not a sign-in kind the Apps list has |
| Semgrep, PagerDuty, Browserbase, CircleCI's local server, Stripe's local server | The local server is marked as no longer maintained |
| Make, MongoDB Atlas, Langfuse, Honeycomb and others in other regions | One entry has one address; only the one named in the entry works |

Not checked far enough to list: Semrush, Klaviyo, Smartsheet, Zoom, Cloudinary,
Algolia, Apollo, Telnyx' documentation server, Globalping, Auth0, Terraform.

## Adding one

Read the publisher's own page, never a third-party list. Use `auth: oauth`
when the server only signs in with the browser. Pin the exact version of a
local program. Do not call a paid service free. Then add the row here.

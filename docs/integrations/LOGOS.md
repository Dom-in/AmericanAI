# Logos in the Marketplace

Which app logos AmericanAI bundles, where each file came from, and the rule that allows it.
The logos name the service an app connects to, nothing else. They belong to their owners,
are not covered by this project's licence ([LICENSING.md](../../LICENSING.md)), and do not
mean a partnership. The Marketplace says so on the Apps list and on every app's page.

This is our reading of public rules, not legal advice. If an owner asks us to stop, delete the
file: the app falls back to its letter tile by itself.

## Rules for adding one

1. Read the owner's own brand or trademark page. Not a logo collection, not a search result.
2. Bundle the logo only when that page allows naming an integration (or this kind of use)
   without asking first. If the page forbids it, asks for written permission or a licence, is
   unclear, or cannot be read: no file. The app shows a letter tile and gets a row under
   "Letter tiles".
3. Take the file from the owner's own download. Keep it byte for byte: no redrawing,
   recolouring, cropping or optimising. Name it after the app's id in
   `apps/desktop/src/features/marketplace/apps/logos/`: `<id>.svg`, or `<id>.light.svg` and
   `<id>.dark.svg`, after the theme it is shown on.
4. Treat the download as untrusted. SVG only, under 40 KB, without scripts, event handlers,
   embedded content, style imports or links to other addresses. Nothing is loaded from the internet.
5. Add a row here with the page, the date and the SHA-256. `logos.test.ts` fails when a file
   has no row, differs from its SHA-256 or contains anything from rule 4.

The app shows logos as plain images without a frame, smaller than our own name and at the
same size for every service. Sign-in screens for AI accounts stay plain text.

## Official logos

All pages read on 2026-12-20.

| App | Owner's rule | What it says | What we do for it |
| --- | --- | --- | --- |
| `github` | [GitHub brand toolkit, Logo](https://brand.github.com/foundations/logo) | "Use a permitted GitHub logo to inform others that your project integrates with GitHub." Not changed, not as our own logo, less prominent than our name, no implied endorsement. The same page says in general that other use needs written permission. | Black Invertocat on light, white on dark, as supplied. |
| `linear` | [Linear brand guidelines](https://linear.app/brand) | The logomark is "a concise way to refer to Linear" in tight layouts. Not altered, no implied relationship, not part of our name, not combined with other graphics. | The logomark alone, without a frame. Linear's `logo-dark.svg` (dark ink) is shown on our light theme and `logo-light.svg` on our dark one. |
| `trello` | [Atlassian trademark guidelines](https://www.atlassian.com/legal/trademark), [logo guidelines](https://atlassian.design/foundations/logos) | Product logos may be used "to identify that your own products are designed for and compatible with Atlassian's products", from an official Atlassian site and without modification. | App logomark, no container, the product's name as alternative text. The server behind this entry is a community project; the card says so. |
| `atlassian` | The same two pages | The same. | The Atlassian mark, because the entry covers Jira and Confluence: the brand version on light, the inverse one on dark. |
| `telegram` | [Telegram logos](https://telegram.org/tour/screenshots) | "Please feel free to use these Telegram logos for article illustrations, graphs, 'forward to Telegram' buttons, etc. Just make sure people understand you're not representing Telegram officially." | One file for both themes; the note about owners and partnership is on the page. |
| `posthog` | [PostHog logo](https://brand.posthog.com/logo#using-the-logo) | "You may use the PostHog logo [...] to refer to PostHog: in your product, docs, integrations lists". Shape and proportions unchanged, no implied endorsement, the colour logo never on a dark background. | The logomark alone, which is meant for small sizes: colour on light, white on dark. |
| `supabase` | [Supabase brand guidelines](https://supabase.com/brand) | "Use the Supabase logos only to refer to Supabase. Do not change the files or the logo colors." The symbol is for small spaces or a row of partner logos. | The green symbol on both themes. |
| `pinecone` | [Pinecone brand guidelines](https://www.pinecone.io/brand/) | Logomark "for tight spaces and grids of partner logos", icon "for app directories, plugin listings, marketplaces". At least 24 px tall, clear space, black or white only. | Black logomark on light, white on dark, about 36 px. |
| `langfuse` | [Langfuse brand assets](https://langfuse.com/brand) | "Use these official Langfuse assets for press, partner pages, and integrations." Not modified, no implied endorsement. | Colour icon on both themes. |
| `neon` | [Neon brand guidelines](https://neon.com/brand) | Assets "to help you reference the Neon brand"; the logomark "in cases where only brand symbols of multiple brands are displayed". Not edited or recoloured. | Colour logomark, the version for each background. |
| `svelte-docs` | [Svelte branding guidelines](https://github.com/sveltejs/branding) | Use "to indicate, imply or assert compatibility or operability with the Svelte library, must be accurate and done in good faith"; no implied endorsement. | The Svelte logo on both themes. |
| `hugging-face` | [Hugging Face brand assets](https://huggingface.co/brand) | "Download the official Hugging Face brand assets to use in your projects." No further conditions on the page. | The logo without text on both themes. |
| `buildkite` | [Buildkite brand assets](https://buildkite.com/about/brand-assets/) | Everyone may use the logos in the ways the page covers, unaltered. The mark is for an icon or a small space, "for any context". | The mark on both themes. |
| `attio` | [Attio brand guidelines](https://attio.com/brand) | "Guidelines and assets for referencing Attio in press coverage and third-party materials." The logomark is for limited space such as logo grids; not recoloured or redrawn. | Dark logomark on light, white on dark. |
| `cal-com` | [Cal.com brand](https://cal.com/brand) | "For tight layouts or logo-only grids, the Cal.com icon is a concise way to refer to Cal.com." | Black icon on light, white icon on dark. |
| `close` | [Close brand kit](https://close.com/brand) | For "partners, developers and the press"; the icon "on its own, where space is tight", also for integration tiles, in its original colours. | The icon on both themes. |
| `netlify` | [Netlify brand assets](https://www.netlify.com/about/#press) | "Download and use the logo assets below. Please do not modify or change the resources." The monogram is for places where the full logo does not fit. | Dark monogram on light, light one on dark. |

### Files

| File | From | SHA-256 |
| --- | --- | --- |
| `github.light.svg` | [GitHub_Logos.zip](https://brand.github.com/GitHub_Logos.zip), `SVG/GitHub_Invertocat_Black.svg` | `693d7abe6f899646cc2e96856723b45e95f71885a54910b2749f6decdf7e1ee1` |
| `github.dark.svg` | same archive, `SVG/GitHub_Invertocat_White.svg` | `ccd84c89b1056345608fc3489357f8acc7397e49a3cdc2d418b6c8016911d47b` |
| `linear.light.svg` | [Linear-Brand-Assets.zip](https://static.linear.app/design-assets/Linear-Brand-Assets.zip?v=3), `logo-dark.svg` | `e683e95a5eb9b360ae06360c0350fd1b5fcf3d2222ef9de8e71fa0bc413dccc3` |
| `linear.dark.svg` | same archive, `logo-light.svg` | `32f9883452188b39787f8242c7bfce723ded255f35f13254e727871d3dae2fd1` |
| `trello.svg` | [trello_app.zip](https://atlassian.design/assets/e546a3882806/logos/trello_app.zip), `svg/Trello_icon.svg` | `8e0693f3d8c757c43cf702bb34e7d57012792355f1a8799207d006cf7d84f211` |
| `atlassian.light.svg` | [atlassian_logo.zip](https://atlassian.design/assets/e546a3882806/logos/atlassian_logo.zip), `Atlassian Mark/SVG/Atlassian mark brand RGB.svg` | `4bde9a5f2253655b939847e8df0434bb718bd979922e2f13008a4ffe750c361d` |
| `atlassian.dark.svg` | same archive, `Atlassian Mark/SVG/Atlassian mark inverse RGB.svg` | `bd4503224b66618b57600d6adf3f03e7a1a783a52319de7bee2dd626544a004e` |
| `telegram.svg` | [Telegram logos archive](https://telegram.org/file/464001088/1/bI7AJLo7oX4.287931.zip/374fe3b0a59dc60005), `Logo.svg` | `54842d414c100f0110f90caf09ff58cd0d229629820e4576bd70befca88befd5` |
| `posthog.light.svg` | [posthog-logomark.svg](https://brand.posthog.com/logo/posthog-logomark.svg) | `f222b8bdb9cf325cc6996f5cffcfa14ee2be660fe9df946c4c13a60bf6b0a305` |
| `posthog.dark.svg` | [posthog-logomark-white.svg](https://brand.posthog.com/logo/posthog-logomark-white.svg) | `7f8f1036757eeb848463693bc16cc23f95cc0c42d01943e971534920df6bb352` |
| `supabase.svg` | [supabase-icon-green-transparent.svg](https://supabase.com/brand-assets/supabase-icon-green-transparent.svg) | `eb9ffcd100ad26228a578100ba7cbfc5b383e4995338d122abdc6a3b4d210ed3` |
| `pinecone.light.svg` | [pinecone-logomark-black.svg](https://www.pinecone.io/images/brand/pinecone-logomark-black.svg) | `34755f91827edbfd409d8edb8a7209b8704cc39af69ac7518640b1016db15add` |
| `pinecone.dark.svg` | [pinecone-logomark-white.svg](https://www.pinecone.io/images/brand/pinecone-logomark-white.svg) | `c24740d54b1f35597587bc03743af8c17e9d0dba7b97d92a5731f7bfacf0bf34` |
| `langfuse.svg` | [langfuse-icon.svg](https://langfuse.com/brand-assets/icon/color/langfuse-icon.svg) | `daeef880d58644fab4fd9ba5d292086c6d69756a39cff94d510f8ddc35312bf3` |
| `neon.light.svg` | [neon-brand-assets.zip](https://neon.com/brand/neon-brand-assets.zip), `logomark/light-background/neon-logomark-light-color.svg` | `2b1aaef0b2de5d30b9a00778a0a9b9df2255be08a939a9521f3c93a46de521cf` |
| `neon.dark.svg` | same archive, `logomark/dark-background/neon-logomark-dark-color.svg` | `6f36debfc1d707351c7bc3a1e771fb24bc47700a622950e7f987edebd13efdef` |
| `svelte-docs.svg` | [svelte-logo.svg](https://raw.githubusercontent.com/sveltejs/branding/master/svelte-logo.svg) | `87df40b8fbb4afb4d720b517c369f7e5f23fb818efc62ad581cb734765c54e1a` |
| `hugging-face.svg` | [hf-logo.svg](https://huggingface.co/datasets/huggingface/brand-assets/resolve/main/hf-logo.svg) | `942cad1ccda905ac5a659dfd2d78b344fccfb84a8a3ac3721e08f488205638a0` |
| `buildkite.svg` | [buildkite-mark.svg](https://buildkite.com/_astro/buildkite-mark.D56ywXpU.svg) | `d3e31ab1ee183c5f2975291d219182d4ae6a37ac33c614fafcfa5d7e146628af` |
| `attio.light.svg` | [attio-logo-pack.zip](https://a.storyblok.com/f/234930/cc1430be9f/attio-logo-pack.zip), `svg/attio-logomark-dark.svg` | `3df48c350dbf8abdaae5512b1358834ac409c18f9ab572e69eb46260d80295ed` |
| `attio.dark.svg` | same archive, `svg/attio-logomark-white.svg` | `be65d187d9c0619e3b45b2429b3823da744e506b579fc4c5b96e587a8ac29a96` |
| `cal-com.light.svg` | [cal-com-brand-assets.zip](https://cal.com/landing/brand/cal-com-brand-assets.zip), `cal-logo-square-black.svg` | `32b037476bc096ebd999fd04a7d0757d397ef578b0439a73ba1880d8b811fcef` |
| `cal-com.dark.svg` | same archive, `cal-logo-square-white.svg` | `08fda9e2ed0065f621e4b6b7baddc58d1de86bf9b76e9e38bd1d4fec0cf98f8b` |
| `close.svg` | [Close-icon-mark.svg](https://close.com/brand-kit/logos/Close-icon-mark.svg) | `b6fd992c4e771f9c66fddab88f00fa78afcc159468eef78155b209d6964e9b55` |
| `netlify.light.svg` | [netlify-logo-monogram.zip](https://www.netlify.com/assets/logos/netlify-logo-monogram.zip), `logo-netlify-monogram-lightmode.svg` | `ad146aed149c194891d572fba8e711354053d102b2f625006f98fe2b076cc5b0` |
| `netlify.dark.svg` | same archive, `logo-netlify-monogram-darkmode.svg` | `423082c0f2f2256c07d866a7856aa4faaf1b9f6a85d9956908ed4341682cd866` |

## Letter tiles

| App | Why there is no logo | Page, read 2026-12-20 |
| --- | --- | --- |
| `notion` | Only marks approved in the brand guidelines or an agreement may be used. The guidelines allow saying that an integration works with Notion, but approve no logo for it. Unclear, so no. | [Trademark guidelines](https://notion.notion.site/Notion-Trademark-Usage-Guidelines-9826313c686a4f6e9d8a48347162714b) |
| `stripe` | The terms cover showing that you are a Stripe user; for other uses they ask you to write to trademarks@stripe.com first. | [Marks usage terms](https://stripe.com/legal/marks) |
| `grafana` | Any use beyond work on Grafana's own open source projects needs a licence agreement or written permission. | [Trademark policy](https://grafana.com/trademark-policy/) |
| `playwright` | A Microsoft project. Microsoft's logos and product icons "can never be used without an express license". We found no separate rule for Playwright's. | [Microsoft trademark guidelines](https://www.microsoft.com/en-us/legal/intellectualproperty/trademarks) |
| `slack` | "Most uses require a specific written license", and the marks may not be distributed or made available to others. | [Slack brand terms](https://slack.com/terms-of-service/slack-brand) |
| `cloudflare`, `cloudflare-docs` | The name may be used in words; "use of the Cloudflare logos [...] requires our written permission". | [Trademark guidelines](https://www.cloudflare.com/trademark/) |
| `aws-knowledge` | Fair use is "in plain text only (no logos)". | [AWS trademark guidelines](https://aws.amazon.com/trademark-guidelines/) |
| `microsoft-learn`, `markitdown` | Microsoft: the same rule as for `playwright`. | [Microsoft trademark guidelines](https://www.microsoft.com/en-us/legal/intellectualproperty/trademarks) |
| `gmail`, `google-calendar`, `google-drive`, `chrome-devtools` | Google's brand features are for uses Google has approved. | [Google trademark guidelines](https://about.google/brand-resource-center/rules/) |
| `openai-docs` | Not "without permission or outside OpenAI's terms"; sign-in and AI services stay plain text here anyway. | [OpenAI brand](https://openai.com/brand/) |
| `gitlab` | "Use of the Logos is not permitted", except for a purpose that is not ours. | [Trademark guidelines](https://handbook.gitlab.com/handbook/marketing/brand-experience/trademark-guidelines/) |
| `hubspot` | No logos or icons "without HubSpot's express written permission". | [Trademark usage guidelines](https://legal.hubspot.com/tm-usage-guidelines) |
| `clickhouse` | "You may use the word mark, but not the logo" to describe how software relates to theirs. | [Trademark policy](https://clickhouse.com/legal/trademark-policy) |
| `shopify-dev` | "Use of our brand assets must be expressly authorized in writing." | [Using our brand](https://www.shopify.com/brand-assets) |
| `postman` | Logo use goes through an approval process. | [Logo approval process](https://www.postman.com/legal/logo-usage/) |
| `heroku` | The rules cover marks licensed under Heroku's terms; nothing for other uses. | [Trademark usage](https://www.heroku.com/policy/trademark/) |
| `square` | For editorial use only; anything else needs permission. | [Press](https://squareup.com/us/en/press) |
| `tavily` | May be used to refer to Tavily, but not "alongside other entities without obtaining formal permission", which a list of apps is. | [Brand](https://www.tavily.com/brand) |
| `astro-docs` | The small logomark needs written consent; the full logo does not fit a small square. | [Press](https://astro.build/press/) |
| `mapbox` | The icon may not be used without the wordmark, and the pair must be at least 30 px tall, which does not fit. | [Brand guidelines](https://www.mapbox.com/brand-guidelines) |
| `expo` | Allowed for integrations, but the owner supplies the symbol in black only. It would be invisible on the dark theme and we do not recolour. | [Brand](https://expo.dev/brand) |
| `mongodb` | Only with the registration sign and, for these assets, after asking. | [Trademark standards](https://www.mongodb.com/legal/trademark-usage-guidelines) |
| `airtable` | Allowed to describe compatibility, but only as icon with wordmark and with a named attribution to the owner. | [Trademark guidelines](https://www.airtable.com/company/trademark-guidelines) |
| `asana` | Written for partners, licensees and "other authorized third parties"; unclear for us. | [Brand guidelines](https://asana.com/brand) |
| `mailerlite` | Needs a statement on our side and describes a permission process; unclear for us. | [Intellectual property guidelines](https://www.mailerlite.com/legal/intellectual-property-guidelines) |
| `zapier` | Logos "for press, partners, and integration builders", under brand guidelines that we could not read. | [Press](https://zapier.com/press) |
| `wikidata` | Wikimedia's pages say most uses outside its own projects need an agreement; its policy page refused our request. | [Brand and logo](https://meta.wikimedia.org/wiki/Brand/logo) |

These owners offer logo files, but the page does not say that others may use them for an
integration, so we treat it as unclear:
`ahrefs` ([media kit](https://ahrefs.com/media-kit)),
`apify` ([brand](https://apify.com/resources/brand)),
`brevo` ([press](https://www.brevo.com/press/)),
`circleci` ([brand](https://brand.circleci.com/)),
`clickup` ([brand](https://clickup.com/brand)),
`customer-io` ([brand](https://brand.customer.io/)),
`datadog` ([press kit](https://www.datadoghq.com/about/resources/)),
`deepl` ([press](https://www.deepl.com/en/press)),
`digitalocean` ([brand](https://www.digitalocean.com/press/brand)),
`exa` ([brand](https://exa.ai/brand)),
`firecrawl` ([brand](https://www.firecrawl.dev/press-brand)),
`jina` ([about](https://jina.ai/about-us/)),
`nuxt-docs` ([design kit](https://nuxt.com/design-kit)),
`perplexity` ([brand](https://www.perplexity.ai/hub/brand)),
`planetscale` ([brand](https://planetscale.com/brand)),
`polar` ([home page](https://polar.sh/)),
`prisma` ([brand](https://www.prisma.io/brand)),
`qdrant` ([brand](https://qdrant.tech/brand-resources/)),
`railway` ([design](https://railway.com/design)),
`resend` ([brand](https://resend.com/brand)),
`sentry` ([branding](https://sentry.io/branding/)),
`tally` ([press kit](https://tally.so/help/press-kit)),
`telnyx` ([media kit](https://telnyx.com/media-kit)),
`todoist` ([press](https://www.todoist.com/press)),
`upstash` ([brand](https://upstash.com/brand)),
`webflow` ([brand](https://brand.webflow.com/)),
`wix` ([design assets](https://www.wix.com/about/design-assets)),
`wordpress-com` ([brand materials](https://automattic.com/press/brand-materials/)).

For these we found no logo rules with a quick look at the usual places (home page links, brand
and press addresses). A rule may exist:
`amplitude`, `brave-search`, `bright-data`, `calendly`, `consensus`, `context7`, `data-gouv-fr`,
`deepwiki`, `fireflies`, `granola`, `grep-code-search`, `honeycomb`, `intercom`,
`jotform`, `kiwi-flights`, `launchdarkly`, `linkup`, `lucid`, `mailgun`, `make`, `mercury`,
`miro`, `mixpanel`, `monday`, `motherduck`, `plain`, `raindrop`, `readwise`, `render`,
`sanity`, `typeform`, `xero`.

`time` and `web-fetch` are small local tools without a service or a logo behind them.

An app that is in neither list has not been checked yet and shows a letter tile.

## Skill icons

The icons of skills are our own drawings (`skills/glyphs.tsx`), part of this project and under
its licence: one per category and special ones for some of AmericanAI's own skills. Skills from
other sources always get their category's icon, so a listing cannot borrow a special one.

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
4. Treat the download as untrusted. SVG only, under 8 KB, without scripts, event handlers,
   styles, embedded content or links to other addresses. Nothing is loaded from the internet.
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

## Letter tiles

| App | Why there is no logo | Page, read 2026-12-20 |
| --- | --- | --- |
| `notion` | Only marks approved in the brand guidelines or an agreement may be used. The guidelines allow saying that an integration works with Notion, but approve no logo for it. Unclear, so no. | [Trademark guidelines](https://notion.notion.site/Notion-Trademark-Usage-Guidelines-9826313c686a4f6e9d8a48347162714b) |
| `stripe` | The terms cover showing that you are a Stripe user; for other uses they ask you to write to trademarks@stripe.com first. | [Marks usage terms](https://stripe.com/legal/marks) |
| `grafana` | Any use beyond work on Grafana's own open source projects needs a licence agreement or written permission. | [Trademark policy](https://grafana.com/trademark-policy/) |
| `playwright` | A Microsoft project. Microsoft's logos and product icons "can never be used without an express license". We found no separate rule for Playwright's. | [Microsoft trademark guidelines](https://www.microsoft.com/en-us/legal/intellectualproperty/trademarks) |
| `slack` | "Most uses require a specific written license", and the marks may not be distributed or made available to others. | [Slack brand terms](https://slack.com/terms-of-service/slack-brand) |

An app that is in neither list has not been checked yet and shows a letter tile.

## Skill icons

The icons of skills are our own drawings (`skills/glyphs.tsx`), part of this project and under
its licence: one per category and special ones for some of AmericanAI's own skills. Skills from
other sources always get their category's icon, so a listing cannot borrow a special one.

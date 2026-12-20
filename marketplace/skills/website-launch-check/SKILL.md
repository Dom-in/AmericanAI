---
name: website-launch-check
description: Go through the last checks before a website goes live or replaces an old one, and end with a clear go or no-go. Use when launching a site, moving to a new domain or host, or replacing an old website.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Website launch check"
  never: "Never publishes the site, changes DNS or presses the launch button. It reports go or no-go with evidence and a person decides."
---

# Website launch check

Mark each line **pass**, **fail** or **not checked**, with evidence such as an
address, a screenshot or a name. "Should be fine" is "not checked".

## 1. Stops the launch

- [ ] Every form was submitted by a person on the final address, and the message
      **arrived** in the inbox somebody reads. Check the spam folder too.
- [ ] A purchase or booking was completed, cancelled, and its confirmation read.
      Payments are in the mode the owner intends: live for a real launch.
- [ ] The site opens on `https`, with and without `www`, and ends on one address.
- [ ] The "keep out of search engines" setting from the test site is off.
- [ ] No placeholder text, sample prices, test accounts or links to the test site.
- [ ] Contact details, opening hours, prices and legal pages were confirmed by
      the owner. Which legal pages are required depends on the country; the owner
      or an adviser confirms it.
- [ ] A backup of the old site exists outside the old host.

## 2. Replacing an old site

List the old addresses from the sitemap, analytics and search console. Every one
with visits or links gets a permanent redirect to its closest match, not to the
home page.

| Old address | Visits | New address | Tested |
|-------------|--------|-------------|--------|

**Email is the classic accident.** Moving a domain can move its mail. Before any
DNS change, save a full copy of the existing records, including `MX` and the
`TXT` records for SPF, DKIM and DMARC, and confirm that they exist at the new
DNS host. Lower the record lifetime a day ahead so that a mistake can be reversed
quickly.

## 3. Quality

- [ ] Main pages on a real phone, in two browsers, and with the keyboard alone.
- [ ] Title and preview picture are right when a link is shared in a chat.
- [ ] A wrong address shows a helpful "not found" page with a 404 status.
- [ ] Visitor statistics count one test visit, and respect the visitor's choice.
- [ ] Icons, dates, currency and language are correct.

## 4. The day itself

Not on a Friday or before a holiday. Write down: who does it, who can undo it, how
to go back, and up to when going back is simple. Orders and messages that arrive
on the new site are lost by going back, so plan to copy them.

Check forms, payments and mail 10 minutes, 1 hour and 1 day after.

## Report

**Go**, **go with known gaps** or **no-go** in the first line. Then every fail
and every "not checked" with a name and a time. Never hide a "not checked".

---
name: web-performance-check
description: Work out why a web page is slow for real visitors and which few fixes matter most, using field data before lab scores. Use when a site feels slow, when Core Web Vitals are poor, or before and after a redesign.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: coding
  display-name: "Web performance check"
  never: "Never promises a score, a ranking or a sales increase, and never reports a measurement nobody took."
---

# Web performance check

## 1. Start with real visitors

Ask for field data: a Core Web Vitals report from the search console, or the
site's own monitoring. A lab test is one visit by one machine. It explains
problems; it does not prove that visitors have them.

Good, for at least 75% of visits, looked at separately for mobile and desktop:

| Metric | What the visitor feels | Good |
|--------|------------------------|------|
| LCP | The main content is there | 2.5 s or less |
| INP | The page answers a tap or key | 200 ms or less |
| CLS | Things do not jump | 0.1 or less |

Source: web.dev/articles/vitals, read on 2026-12-20. Check that page if much
time has passed. INP needs a real person, so lab tools show Total Blocking Time
instead. Do not report one as the other.

With no field data, say so and label every number "lab, one device".

## 2. Choose pages

Three to five page types, not one home page: entry page, list, detail, and the
page where people pay or sign up. Test logged out, with a cold cache, on a
mid-range phone profile, three runs each, and take the median.

## 3. Find which part of the wait it is

**Slow LCP.** Name the LCP element, then split its time:

1. Long wait for the first byte: server work, redirects, no cache.
2. The browser finds the image late: it is a CSS background, inserted by script,
   or marked `loading="lazy"`. The main image must not be lazy.
3. The file downloads slowly: too many pixels or an old format.
4. It is ready but not painted: blocking styles, fonts, or scripts that hide the
   page until they finish.

**Poor INP.** Find the interaction, then the long task behind it. Usual causes
are third-party tags, a handler that redraws everything, and very large pages.

**Poor CLS.** Images, ads and embeds without reserved size, banners pushed in at
the top, a font swap with different widths.

## 4. Rank the fixes

| Fix | Page types | Evidence | Expected effect | Effort | Risk |
|-----|------------|----------|-----------------|--------|------|

Put first what affects the most visits. List every third-party tag with its
purpose and who asked for it; removing one is often the cheapest fix, but it is
the owner's decision.

## Report

Three fixes to do now, the measurements with device and date, what was not
tested, and a date to look again. Field data commonly covers a rolling period of
weeks, so a fix does not show there the next day.

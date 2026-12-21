---
name: community-announcement
description: Write an announcement for a Discord server, game community or forum - an update, patch notes, a rule change, downtime or an event - that members read to the end and understand. Use when something changes for members, a server update or maintenance is coming, or a past announcement caused confusion.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: community
  display-name: "Community announcement"
  never: "Never posts the announcement, pings members or changes server settings. It writes the text for a moderator to post."
---

# Community announcement

## 1. Facts first

- What is changing, starting when (date, time and time zone), for whom.
- Why, in one honest sentence. Members accept changes they understand.
- What members must do, if anything, and by when.
- Where to ask questions, and who answers.

If a fact is not settled ("we hope to be back by 8"), say it is an estimate.

## 2. Pick the shape

| Kind | Shape |
|------|-------|
| Update or patch notes | Headline, the three changes most people notice, then the full list grouped as added / changed / fixed / removed |
| Rule change | The new rule word for word, what it replaces, when it applies, why |
| Downtime or maintenance | Start and expected end, what will not work, where updates will appear |
| Event | What, when, how to join, rules, prizes only if confirmed |
| Incident or apology | What happened, who was affected, what was done, what changes now |

## 3. Write for chat

- First line says the news. Members often read only the preview.
- Short lines and lists. One idea per line.
- Times written so everyone can read them. On Discord, a timestamp tag such as
  `<t:1767225600:F>` shows each member their local time; the moderator fills in
  the number for the real time. Elsewhere, give UTC and one or two main zones.
- Bold only for what members must not miss.
- Emoji only if the server usually uses them, and not instead of words.

**Pings**: suggest `@everyone` only for what affects everyone and needs action
soon, such as downtime or a rule change. Otherwise a role ping or none. The
moderator decides.

## 4. Patch notes

- Describe changes by what players notice, not by code names: "Cars no longer
  fall through the bridge in Northwood", not "Fixed collision LOD bug".
- Balance changes: old and new value, and the reason.
- Known problems that are not fixed yet: list them honestly.
- Credit community members who reported bugs, if they agreed to be named.

## 5. Rule changes

Quote the rule exactly. Say whether it applies to past behaviour (it usually
should not). Link to the full rules. Expect questions; prepare two or three
short answers for moderators.

## 6. Check

- [ ] Every date has a time zone or a timestamp tag.
- [ ] No promises about dates or prizes that the owner has not confirmed.
- [ ] No member is named in a negative way.
- [ ] Fits in one message, or is split at clear headings.

## Hand over

The announcement, a one-line short version for other channels, suggested ping,
prepared answers for moderators, and facts still to confirm.

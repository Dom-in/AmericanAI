---
name: discord-server-permissions
description: Set up or check the roles and channel permissions of a Discord server so that members, moderators and bots can do their job and nothing more. Use when creating a Discord server, adding a bot or moderators, when somebody sees a private channel they should not, or after a raid or a stolen account.
license: AGPL-3.0-only
metadata:
  author: AmericanAI
  version: "1.0.0"
  category: community
  display-name: "Discord server permissions"
  never: "Never changes roles, channels or members itself, and never asks for a bot token or sign-in details. It writes a plan that the server owner carries out."
---

# Discord server permissions

Discord's own description is at docs.discord.com/developers/topics/permissions
(read on 2026-12-20). Menus change; the rules below come from that page.

## 1. How it is decided

1. Everyone has the rights of `@everyone`. Each role **adds** to them. On the server
   level nothing is taken away by a role.
2. A channel can then allow or deny. Order: `@everyone` in this channel, then all
   roles of the member together, then the member personally.
3. Between roles in a channel, **allow wins over deny**. A "muted" role with a deny
   fails as soon as another role of that person has an explicit allow there.
4. **Administrator** ignores all of this, including private channels.
5. A bot can manage only roles and members **below** its own highest role.

## 2. Ask for the current state

List of roles from top to bottom, how many people have each, the rights of
`@everyone`, all roles with Administrator or a "Manage ..." right, the channels with
their own settings, the bots with their role. No screenshots that show tokens or
webhook addresses.

## 3. Dangerous rights first

| Right | Who should have it |
|-------|--------------------|
| Administrator | The owner, perhaps one trusted deputy. No bot that does not explain why |
| Manage Server, Roles, Channels, Webhooks | Few, by name. A webhook address lets anyone who has it post there |
| Ban, Kick | Experienced moderators |
| Time out, Manage Messages, Manage Threads | Moderators |
| Mention @everyone and all roles | The team. Taken from `@everyone` |

Switch on the requirement that moderators use two-factor sign-in.

## 4. A simple arrangement

Top to bottom: **Owner · Admin · moderation bot · Moderator · other bots · Regular ·
Member · @everyone**. Colours and hobbies are roles without any rights, at the
bottom.

- Deny "view channel" to `@everyone` in a private category and allow it to the one
  role. Channels that follow their category stay right when you add new ones.
- Announcements: everyone reads, only the team writes.
- A log channel for the team that moderators can read and not clear.
- Give each bot the rights on its list of functions, one by one.

## 5. Test it

Use Discord's "view server as role" for every role, and a second ordinary account
for the new-member path. Check: can a new member read the private channels, mention
everyone, post a link in announcements? Can a moderator give themselves a higher
role?

## Hand over

| Change | Now | Afterwards | Why | Risk if left |
|--------|-----|------------|-----|--------------|

Start with the riskiest. Include the order of steps, so that no one locks themselves
out, the test list, and a date every three months to remove old moderators, unused
bots and webhooks.

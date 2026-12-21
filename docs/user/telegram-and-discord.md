# Telegram and Discord

[Back to Getting started](GETTING_STARTED.md)

There are four separate things. All but the last are off until you set them up.

| What | What it does |
|---|---|
| [Telegram](#telegram-approve-from-your-phone) | Approve, deny and stop from your phone |
| [Discord bot](#discord-bot-write-to-your-employees) | Write to your employees from Discord |
| [GitHub news in Discord](#github-news-in-a-discord-channel) | Post what happens in your repositories to a channel |
| [Discord status](#discord-status) | Show on your profile that you use AmericanAI. **On by default** |

AmericanAI must be running on your computer for any of them.

## Telegram: approve from your phone

AmericanAI writes to you through a Telegram bot of your own. It can:

- show actions that wait for your approval, with buttons to approve or deny;
- tell you about tasks and spending limits;
- take **/stop**, which engages the emergency stop. Only your computer can release
  it.

Critical and destructive actions can only be denied from the phone. You cannot chat
with your employees there.

Set it up in **Settings > Alerts and phone > Telegram phone approvals**:

1. In Telegram, open **@BotFather**, send `/newbot`, choose a name, and copy the
   token it gives you.
2. In AmericanAI, choose **Set up** and paste the token.
3. Choose **Pair phone**. The app shows a code that works once, for 10 minutes.
4. In Telegram, open a private chat with your bot and send the code.

Safety:

- Only the owner can set this up. One phone is paired; messages from anyone else are
  ignored.
- Typed messages never approve anything. Only the buttons do, once each.
- Text that looks like a password or key is taken out before it is sent.
- **Turn off** deletes the token and the pairing.

Messages pass through Telegram's servers. Do not use it if that is a problem for you.

## Discord bot: write to your employees

A bot that belongs to you lets you ask an employee, add tasks, see who is working,
pause work and stop everything from Discord. Set it up in **Marketplace > Apps >
Discord bot**. The page leads you through each step.

- Only people on your list are heard, after they confirmed their account with a code.
  Everyone on the list acts as you, so add only people you trust fully.
- **Approvals from Discord** are off. You can turn them on for one account. Waiting
  actions then come to its direct messages with a one-time code to type. Risky
  actions can only be denied there.
- This was tested with a stand-in for Discord, not yet with the real Discord.

## GitHub news in a Discord channel

**Marketplace > Apps > GitHub updates in Discord** posts short messages about your
repositories to one channel. It only posts and takes no orders. The steps are in
[Extensions](../user-guide/extensions.md#post-project-news-to-discord).

## Discord status

If the Discord app is running on the same computer, your profile shows that you use
AmericanAI, the way Discord shows a game. Friends and people in your servers can see
it. This is **on by default**, at the level **Basic**.

| Level | What others see |
|---|---|
| **Basic** | "Running an AI company", and how many employees are working. No names. |
| **Detailed** | Also the company's name, the kind of work, for example "Fixing a bug", and the repository's name. |

It also shows how long the app has been open, and a **Try AmericanAI** button that
opens the project's page on GitHub. It never shows task texts, what you write to the
AI, file names or conversations. While the app is locked it only says "Using
AmericanAI".

Turn it off, or choose what it shows, in **Settings > Alerts and phone > Discord**.
You can also turn off activity sharing in Discord's own privacy settings.

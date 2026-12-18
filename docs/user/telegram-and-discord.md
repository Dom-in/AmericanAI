# Telegram and Discord

[Back to Getting started](GETTING_STARTED.md)

## Telegram

**Coming soon.** Built and being tested, not connected to the app yet.

Telegram lets AmericanAI message you on your phone through your own Telegram
bot. It is optional and **off by default**. Nothing is sent anywhere until you
set it up.

What it will do:

- tell you when an approval is waiting, when a task finishes, and about
  budgets;
- let you send **/stop** from your phone to engage the emergency stop.
  Releasing the stop is only possible at your computer.

**Approving from your phone comes later.** At first, approve and deny buttons
in Telegram will be refused. The most dangerous actions can never be approved
from the phone, only at your computer.

How setup will work:

1. In Telegram, open **@BotFather**, send `/newbot`, pick a name, and copy the
   token it gives you.
2. In AmericanAI, open the Telegram section in **Settings** and paste the
   token. It is kept in Windows Credential Manager.
3. Choose **Pair phone**. The app shows an 8-character code, valid for 10
   minutes.
4. In Telegram, open a private chat with your new bot and send the code. The
   status changes to **Paired**.

Safety rules:

- Only one phone (one Telegram sender) is paired. Messages from anyone else
  are ignored and logged.
- Typed messages never approve anything. Only buttons do, and each button
  works once.
- Text sent to Telegram is cleaned of anything that looks like a password or
  key.
- **Turn off** deletes the bot token and the pairing.

Messages pass through Telegram's servers. Do not use it if that is a problem
for you.

## Discord presence

**Coming soon.** It is being built right now and is not in the app yet.

When it is ready, your Discord friends and servers can see that you are using
AmericanAI, the way Discord shows a game you are playing:

- "Playing AmericanAI", with the AmericanAI logo;
- a short line such as "Running an AI company" and "3 employees working",
  or "Idle" or "Work paused";
- how long AmericanAI has been running;
- a **Try AmericanAI** button that opens the AmericanAI page on GitHub.

It only works while the Discord app is running on the same computer. If
Discord is closed, nothing happens and nothing breaks.

### On by default

The presence is **on by default**. It starts at the **Basic** level.

| Level | What your friends see |
|---|---|
| **Basic** (default) | "Running an AI company" and how many employees are working. **No names**: no company name, no project name. |
| **Detailed** | Adds the company name and a short focus, for example "Fixing CI on AmericasM". |

Even at **Detailed**, it never shows task text, what you typed to the AI,
file names, conversations or any secret. The app is built so it cannot pass
those to Discord.

### Turn it off

Planned controls, in AmericanAI's settings:

- a switch to turn the Discord presence off completely (your status is
  cleared at once);
- the level: **Basic** or **Detailed**;
- show or hide the running time;
- show or hide the **Try AmericanAI** button.

You can also hide it from Discord itself, at any time: in Discord, open
**User Settings > Activity Privacy** and turn off sharing your detected
activity. That hides all your app activity, not just AmericanAI.

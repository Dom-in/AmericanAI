# Accounts and models

AmericanAI reaches AI models only through accounts you connect. Each account is
one way to reach models: a provider API key, a sign-in with your own plan, a server
on this computer, or a custom endpoint. You can add several accounts for the same provider to spread
load or keep a fallback.

## An API key is not a subscription

- An **API key** comes from the provider's developer website. The provider bills you
  for what you use, under your own agreement with them. The note shown for each
  provider in the add dialog says where to get one.
- **Signing in with your account** uses a plan you already have, such as Claude or
  ChatGPT, within that plan's limits. It works only where the provider allows it. See
  [Connecting your AI](../user/connecting-ai.md#2-sign-in-with-your-account).

Paying for Claude.ai or ChatGPT does not give you an API key.

Your key is saved to the Windows credential store. It is never written to the
database and cannot be displayed again in the app.

## Add a cloud account

1. Open **More > AI accounts** and choose **Add account**.
2. Pick the provider (use **Filter providers** to search).
3. Fill in:

   | Field | What it means |
   |---|---|
   | Account name | How the account appears everywhere in the app |
   | API key | The key from the provider |
   | Base URL | Leave empty for the provider's default. Needed for **Custom** endpoints |
   | Group | A label for related accounts. Routing does not use it yet |
   | Priority | Lower is tried first when the router chooses an account or falls back. Default 100 |
   | Monthly limit (USD) | Once this month's recorded cost reaches it, the router stops using this account |

4. Choose **Add and test**.

## Add a local model

1. Start the server and load a model in it.
2. Open **More > Local AI** and choose **Detect on default ports**.
3. Choose **Add** next to a server that answered. Its models appear under
   **Local models** with their size on disk.

Requests to a local server never leave this computer and carry no per-token
charge. A server on another port or machine can be added by hand on
**AI accounts** with its Base URL.

## Preferred model per account

1. On **AI accounts**, choose the pencil (**Edit**) next to an account.
2. Under **Preferred model**, pick one of the account's models, or keep
   **Automatic** to let the router choose among the account's models.
3. Choose **Save changes**.

The preferred model gets a clear boost when the router chooses among that
account's models.

## Models

**More > AI Models** lists every model your accounts report. Nothing is a
built-in list: what a provider does not report is shown as unknown.

- **Discover models** asks every enabled account again.
- **Add model manually** registers a model the provider does not list.
- Open a model to correct its details: display name, context window, price per
  million tokens, capabilities, a **Tier** from 1 (light) to 5 (frontier) used as
  a routing hint, and strengths. You can also disable a model, which removes it
  from routing and the model picker.

Employees have a **Model policy** (shown on their profile) with a preferred tier
and needs such as tool use, vision or local models only.

### Any model, your choice

Every connected model appears wherever you choose a model for the boss or an
employee: **New company**, the fallback editor and **Hire**. When the app only
advises against one (not rated yet, a tier below the position's or the job's,
no tool support, a small context, no image input), it is not hidden or greyed
out: it is marked **May not work well** with what may not work, for example
"It is not known whether it can use tools". You confirm once (the fallback
editor asks **Keep models with warnings?**, **Hire** and **New company** show
the warning before you confirm); your choice is recorded with the warning.

Still switched off, with the reason: a connection that is not ready (signed
out, limit reached, turned off), a model no connected account offers, and
coding apps that cannot plan or answer by themselves. Automatic choices (the
boss setting up hires, autopilot hiring, the router's substitutes) still take
only models that fit; your choice applies to the one employee you made it for.

## Fallback order

When the chosen account or model cannot answer, the router tries the next usable
candidate. It skips accounts that are disabled, cooling down or over their
monthly limit, and ranks the rest using account **Priority** (lower first), each
account's preferred model, health, and what is known about cost, speed and
reliability. There is no drag-to-sort list; **Priority** sets the order.

In **Model chat**, the account and model you picked are tried first. If
another one answers, the reply is marked "fell back from …".

## When a model hits a limit: work is never lost

AmericanAI keeps each employee's work (transcript, notes, tool calls) saved after
every step, so any model can pick it up.

1. If a provider reports a rate limit or exhausted quota, the account is marked
   **Degraded** or **Unavailable** for a cooldown.
2. A running employee hands its work to another model. The run shows
   **Switching model**, and the run page lists it under **Model switches and
   handovers**.
3. If no account or model can serve the work right now, the run shows
   **Waiting for a model**. It continues by itself when an account becomes usable
   again (the app checks every 30 seconds). On **Who is working**, **Retry … waiting for a
   model** tries at once, for example after you fixed a key.
4. If the app closes mid-work, the run is picked up at the next start.

## Account maintenance

On **AI accounts**, each row has:

- **Test**: tests the connection and refreshes the account's model list.
- The **Enabled** switch: a disabled account is kept but not used.
- **Clear error and cooldown**: shown after a failure. Use it once you have fixed
  the cause, then **Test**.
- **Edit**: type a new key only to replace the stored one.
- **Remove**: deletes the stored key and model listing. Usage history and
  conversations that used the account are kept.

Usage and cost per account and model are on **More > Analytics**. Costs are
known only when a price is known; unknown cost is shown as unknown, not $0.00.

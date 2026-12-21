# Connecting your AI

[Back to Getting started](GETTING_STARTED.md)

AmericanAI has no AI of its own. Your employees think with the AI you
connect. You connect it in the **Agents** tab, under **AI Resources**.

There are three ways to connect. One provider can have more than one. For
example, you can have a Claude API key and a Claude Code sign-in side by side.

| Way | What you need | Who bills you | Status |
|---|---|---|---|
| API key | A key from the provider's developer website | The provider, for every request | Available now |
| Sign in with your account | The provider's own app, signed in by you | Your subscription with the provider | Available now (Claude, ChatGPT and a few more) |
| Local model | A model server running on your computer | Nobody: it runs on your machine | Available now |

## 1. API key

**Available now.**

An API key is a password a provider gives you for programs to use. It is not
the same as a chat subscription. Paying for Claude.ai or ChatGPT does not give
you an API key. Most providers sell API use separately, by the amount you use.

Steps:

1. Open **AI Resources > Agents** and choose **Add account**.
2. Pick the provider. Read the note shown for it. It says where to get a key.
3. Type a name for the account and paste the key.
4. Leave the address field empty unless you know you need it.
5. Choose **Add and test**. The app checks the key and lists the models.

Good to know:

- Your key goes into Windows Credential Manager. The app never shows it again.
  To change it, type a new one.
- Some connection tests send a tiny request. A provider may charge for it.
- Prices come from the provider. When a price is not known, the app says
  "Unknown". It never shows an unknown price as zero or as free.
- **Priority**: lower numbers are tried first. Default is 100.
- **Monthly limit**: once this month's recorded cost reaches it, the app stops
  using that account. See [budgets](safety-and-budgets.md#budgets).

Which providers cost money? Almost all of them. A few examples from the
provider research:

- **Anthropic (Claude) API**: paid. There is no free tier. You buy credit first.
- **Google Gemini API**: some models have a free tier with low limits. Google
  may use what you send on the free tier to improve its products. Paid use has
  higher limits.
- **Mistral**: the free "Vibe" mode has no API access. The paid Pro and Team
  plans include a monthly API allowance, used through an API key.
- **DeepSeek**: paid. You top up a balance first.

Always check the provider's own pricing page. Prices and free tiers change.

## 2. Sign in with your account

**Available now.** Open **Connect an AI** and choose **Continue with Claude** or
**Continue with ChatGPT**. You sign in on the provider's website. What is
connected is listed at the top of the page; **Add account** shows every way to
add one more.

### More than one Claude account

You can keep, say, a work and a private Claude account side by side:

1. Under **Another Claude account**, choose **Add account** and give it a name.
2. Sign in on Anthropic's page. Your browser may still be signed in to your
   other account, so check which one the page shows.
3. Choose which employees use which account.

Each account has its own sign-in, sign-out and limits. AmericanAI never moves
work to another account because one has reached its limit; that work waits.
**Remove** signs the account out and deletes the folder AmericanAI made for it.
These sign-ins are not in your backups.

Several accounts are for separate uses, never for getting around a plan's
limits.

You can also save several ChatGPT accounts. One is used at a time, and you
choose which. While a plan is at its limit you cannot change accounts here,
because OpenAI does not allow switching to get around a limit. Google
Antigravity and GitHub Copilot keep one account each,
because their makers describe no way for other programs to keep several apart.

### How it works

Some people pay for a subscription and have no API key. These providers let it
be used here:

| Product | How it works | Cost |
|---|---|---|
| **Claude Code** (Anthropic) | You install Claude Code from Anthropic. You sign in once, in Anthropic's own window, with your Claude plan. AmericanAI then hands whole tasks to Claude Code. | Your Claude plan. Pro, Max and higher plans are paid. Whether the Free plan includes Claude Code is not confirmed. |
| **ChatGPT** (OpenAI) | You sign in on OpenAI's website and allow AmericanAI to use your plan. No other app is needed. AmericanAI then sends requests to OpenAI on your plan. | Your ChatGPT plan. OpenAI lists Go, Plus, Pro and Business; a free account usually does not work here. |
| **Antigravity** (Google) | You install Antigravity's command-line app from Google. You sign in once with your Google account. AmericanAI then hands whole tasks to it. | Google offers a personal plan with a weekly allowance that Google can change. Higher plans are paid. Google may use what you send to improve its products unless you turn that off in Antigravity's settings. |

Rules AmericanAI follows, and will keep following:

- **AmericanAI never sees your password.** You sign in on the provider's own
  site or app. Claude Code and Antigravity keep their sign-ins themselves. The
  ChatGPT sign-in is made for AmericanAI: it is kept in Windows Credential
  Manager on this computer, never in the database, logs or backups.
- **It only offers sign-in where the provider allows it.** Where the
  provider's terms do not allow it, the option is shown but switched off, with
  the reason.
- **It uses the subscription the way the provider allows.** For Claude Code,
  that means one task at a time by default, because Anthropic's plan limits
  assume ordinary personal use. For Antigravity, it hands over whole tasks, not
  single questions.

**Changing files.** An employee may change files only after you allow it. The
first time, their task stops and shows the button **Allow … to change files**.
Claude Code then reads and changes files in the task's own folder and nowhere
else. It cannot run commands or tests, and it cannot use the web. If the work
needed that, the result should say what was not run. This needs Claude Code
2.1.314 or newer; an older one does not start, and the task asks you to update it.
When Claude Code wanted to change a file and was not allowed, the task says which
one. The page **AI apps on this PC** shows for every app what is known about it
changing files.

Providers where sign-in is **not** possible:

- **Gemini**: Google ended subscription sign-in for its Gemini command-line
  app. Use an API key, or use Antigravity with your Google account.
- **DeepSeek**: the chat app login is not an API key. Use an API key.
- **Freebuff**: its terms require a person to be present in every session. AI
  employees cannot use it.
- **Mistral**: use an API key from your Pro or Team plan.

## 3. Local model

**Available now.**

A local model runs on your own computer. It needs no key. Requests stay on
your machine, unless you point the account at another computer.

Supported model servers include Ollama, LM Studio, llama.cpp, LocalAI and
vLLM.

Steps:

1. Install a model server yourself and load a model in it. AmericanAI does not
   install model servers or download models.
2. Open **AI Resources > Local AI** and choose **Detect on default ports**.
3. Next to a server that was found, choose **Add**.

Good to know:

- Local models are often weaker than the best cloud models. The app may not
  let a weak model be the boss of a company.
- Your computer needs enough memory for the model you pick.
- Some servers can also reach paid cloud models. Those are not free just
  because they appear in a local list.

## The new Agents tab

**Coming soon.** Today the Agents tab is a simple list of accounts with
priority and a monthly limit. A fuller screen is built and waiting to be
connected. It will show, per connection:

- its health (working, rate limited until a time, out of credit, sign-in
  problem, provider down);
- a test button that says whether the test costs money;
- the provider's published free and paid facts, each with its source and date;
- remaining credit, only where the provider reports it;
- per-model on and off switches and limits.

## More

- The existing guide page [Accounts and models](../user-guide/accounts-and-models.md)
  has more detail on today's screens.

# Connecting your AI

[Back to Getting started](GETTING_STARTED.md)

AmericanAI has no AI of its own. Your employees think with the AI you connect. The
first start asks for one. Later, open **More > AI accounts**, or type "connect an
account" in the search (Ctrl+K).

There are three ways, and you can use several side by side. For example, you can
have a Claude key and a Claude sign-in.

| Way | What you need | Who bills you |
|---|---|---|
| Sign in with your account | The provider's own website or app, signed in by you | Your plan with the provider. AmericanAI adds no charge |
| API key | A key from the provider's developer website | The provider, usually for every request |
| Local model | A model server running on your computer | Nobody: it runs on your machine |

## 1. API key

An API key is a password a provider gives you for programs to use. It is not
the same as a chat subscription. Paying for Claude.ai or ChatGPT does not give
you an API key. Most providers sell API use separately, by the amount you use.

Steps:

1. Open **More > AI accounts** and choose **Add account**, then the card for a key.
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
  using that account. See [spending limits](safety-and-budgets.md#spending-limits).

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

Open **Connect an AI** and choose **Continue with Claude** or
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

Rules AmericanAI follows:

- **AmericanAI never sees your password.** You sign in on the provider's own
  site or app. Claude Code and Antigravity keep their sign-ins themselves. The
  ChatGPT sign-in is made for AmericanAI: it is kept in Windows Credential
  Manager on this computer, never in the database, logs or backups.
- **It only offers sign-in where the provider allows it.** Where the
  provider's terms do not allow it, the option is shown but switched off, with
  the reason.
- **Not tried with a real account yet.** If a sign-in fails, please report it, without
  passwords or keys.
- **It uses the subscription the way the provider allows.** For Claude Code,
  that means one task at a time by default, because Anthropic's plan limits
  assume ordinary personal use. For Antigravity, it hands over whole tasks, not
  single questions.

**The first use asks you.** When an employee wants to start Claude Code or another AI
app for the first time in a company, the work waits. You find the question under
**Approvals**, on the task's page and on **AI apps on this PC**. Your yes counts for
everyone in that company who works through this app. After a no, choose **Ask me
again** on **AI apps on this PC** if you change your mind. Answers in the chat are asked
about separately.

**Changing files.** An employee may change files only after you allow it. The
first time, their task stops and shows the button **Allow … to change files**.
Claude Code then reads and changes files in the task's own folder and nowhere
else. It cannot run commands or tests, and it cannot use the web. If the work
needed that, the result should say what was not run. This needs Claude Code
2.1.314 or newer; an older one does not start, and the task asks you to update it.
When Claude Code wanted to change a file and was not allowed, the task says which
one. The page **AI apps on this PC** shows for every app what is known about it
changing files.

This was tested against a stand-in program only, not the real Claude Code.

Providers where sign-in is **not** possible:

- **Gemini**: Google ended subscription sign-in for its Gemini command-line
  app. Use an API key, or use Antigravity with your Google account.
- **DeepSeek**: the chat app login is not an API key. Use an API key.
- **Freebuff**: its terms require a person to be present in every session. AI
  employees cannot use it.
- **Mistral**: use an API key from your Pro or Team plan.

## 3. Local model

A local model runs on your own computer. It needs no key. Requests stay on
your machine, unless you point the account at another computer.

Supported model servers include Ollama, LM Studio, llama.cpp, LocalAI and
vLLM.

Steps:

1. Install a model server yourself and load a model in it. AmericanAI does not
   install model servers or download models.
2. Open **More > Local AI** and choose **Detect on default ports**.
3. Next to a server that was found, choose **Add**.

Good to know:

- Local models are often weaker than the best cloud models. The app may not
  let a weak model be the boss of a company.
- Your computer needs enough memory for the model you pick.
- Some servers can also reach paid cloud models. Those are not free just
  because they appear in a local list.

## See how your AI is doing

- **AI accounts** shows for each account whether it works, and has a **Test** button.
  Some tests cost a little; the app asks before those.
- **AI health and limits** shows recent errors, recorded use and known limits.
- **AI Models** lists every model. You can switch one off and give it your own rating.
- When a key was refused, the tasks that waited go on after a new key or a successful
  test.

## More

- [Accounts and models](../user-guide/accounts-and-models.md) has more detail.

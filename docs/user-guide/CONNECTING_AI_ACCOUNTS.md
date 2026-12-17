# Connecting AI accounts

AmericanAI uses AI models through accounts that you connect: API accounts
with cloud providers, and model servers running on your own computer. This
guide explains what you need, how to add an account, and what the settings
mean.

**Status: describes the AI Accounts and Local AI screens of the desktop
application as of 2026-12-17, written from the source code. The author did
not run the application or connect any real provider account.**

## What you need: an API key, not a subscription login

Cloud providers sell two separate things:

| | For | Works with AmericanAI |
|---|---|---|
| A subscription to their chat product (Claude Pro or Max, ChatGPT Plus or Pro, and similar) | Using the provider's own app or website | **No** |
| API access, with a key from the provider's developer console, billed by usage | Programs like this one | **Yes** |

A subscription does not include API access. Paying for Claude Pro or ChatGPT
Plus does not give you an API key, and your subscription login cannot be
entered here.

AmericanAI does not log into provider websites, does not use browser session
cookies, and does not pretend to be a provider's official app to reach a
subscription. That would break the providers' terms and could get your
account closed. If a provider offers an official way for other applications
to use a subscription, it may be added later; none is supported now.

API usage is charged by the provider to you, per request. Check the
provider's prices and set a spending limit in the provider's own console.

## Supported providers

Anthropic, OpenAI, Google Gemini, xAI, DeepSeek, Mistral, OpenRouter,
Together, Fireworks, Groq, Perplexity, Cohere, Hugging Face; local servers
Ollama, LM Studio, llama.cpp, LocalAI and vLLM; and "Custom" for any other
service that speaks the OpenAI chat API. Details and limits are in
[../integrations/PROVIDERS.md](../integrations/PROVIDERS.md).

None of these has been verified by an automated test against the live
service. Anthropic, OpenAI and Ollama have their own connection code; the
others share one OpenAI-compatible connection, so less common features may
behave differently from provider to provider.

## Add a cloud account

1. Open **AI Accounts** and choose to add an account.
2. Pick the **Provider** from the list on the left (there is a filter box).
3. Fill in:

   | Field | Meaning |
   |-------|---------|
   | Account name | How the account appears in the application. Use it to tell several accounts of one provider apart |
   | API key | The key from the provider's developer console |
   | Base URL | Pre-filled. Change it only for a proxy, a regional endpoint or a Custom provider |
   | Group | Optional label for related accounts |
   | Priority | Lower is preferred. Default 100 |
   | Monthly limit (USD) | A spending ceiling for the account |
   | Preferred model | A model of this account, or Automatic |

4. Save. The connection is tested as soon as the account is saved, by asking
   the provider for its model list. If the key or address is wrong you are
   told why.

You can add several accounts for the same provider.

**About Group, Priority, Monthly limit and Preferred model:** these are
stored now and are meant for automatic model selection, which the
application does not do yet. Today they do not change which model answers
your messages (you choose that yourself), and **the monthly limit does not
stop you from sending messages**. Set real spending limits with the
provider.

## Add a local model server

1. Start your model server (Ollama, LM Studio, llama.cpp, LocalAI or vLLM)
   and load a model in it. AmericanAI does not install, start or download
   models.
2. Open **Local AI**. The application checks the usual addresses on this
   computer and shows which servers answered.
3. Add a detected server. Its models appear under AI Models.

Requests to a local server stay on your computer and have no per-token
charge. If a local model's abilities (for example tool use or image input)
are shown wrongly, correct them on the AI Models screen.

## After adding

- **Test / refresh.** The action that lists the account's models also tests
  the connection and refreshes the model list. Use it after changing a key or
  when a provider releases new models.
- **Enable or disable.** A disabled account is kept but not used.
- **Edit.** Entering a new API key replaces the old one and clears any error
  state.
- **Clear error and cooldown.** After a failure the account may be marked
  degraded or unavailable for a period (a rate limit for as long as the
  provider asked; an exhausted quota for an hour; a rejected key for several
  hours). Use this once you have fixed the cause.
- **Remove.** Removing an account deletes its key from Windows Credential
  Manager. Usage already recorded and conversations that used it are kept.

## Models

On **AI Models** you can filter the list, see each model's context size and
capabilities, and:

- add a model by hand when the provider does not list it (Perplexity, for
  example, has no model list);
- correct a model's details, including its price, if the provider did not
  supply them.

AmericanAI has no built-in list of models or prices. What you see is what the
provider reported, plus your corrections.

## Where your key is kept

In Windows Credential Manager, under the name AmericanAI. It is not written
to the application's database, settings or logs, and the application has no
function that shows a saved key again. If you lose a key, create a new one
at the provider and edit the account. More detail is in the [FAQ](FAQ.md).

## Problems

| What you see | Likely cause |
|--------------|--------------|
| Authentication error on save | Wrong key, a key for a different provider, or a key without access to the API |
| Quota or billing error | The API account has no credit. A chat subscription does not add any |
| Rate limited | Too many requests for your API tier. Wait, or use another account |
| No models listed | The provider does not offer a list (add models by hand), or the Base URL is wrong |
| Local server "Not detected" | The server is not running, or listens on a different port. Add it with the right Base URL |
| Network error | No connection, a firewall, or a wrong address |

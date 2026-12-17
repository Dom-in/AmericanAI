# Frequently asked questions

Short, direct answers about what the AmericanAI desktop application does
today.

**Status: describes the application as of 2026-12-17, written from its source
code. The author did not run the application or use a real provider
account.** Where an answer is "not yet", it says so.

## Is it free?

The application itself has no price, licence check or payment code in it. The
source is marked proprietary and there is no public release, so "free" is not
something this guide can promise about the future.

Using AI models is not free unless you run them yourself:

- **Cloud providers charge you directly** for API usage, per request, on your
  own account with them. AmericanAI adds nothing and takes nothing.
- **Local models** (Ollama, LM Studio and similar) cost nothing per request;
  you pay in hardware and electricity.
- The offline mock provider costs nothing because it is not an AI. It returns
  scripted text for trying the interface.

## Which accounts work?

Accounts with an **API key**: Anthropic, OpenAI, Google Gemini, xAI,
DeepSeek, Mistral, OpenRouter, Together, Fireworks, Groq, Perplexity, Cohere,
Hugging Face, and any service compatible with the OpenAI chat API. Local
servers: Ollama, LM Studio, llama.cpp, LocalAI, vLLM.

**Subscriptions to chat products do not work**: Claude Pro or Max, ChatGPT
Plus or Pro, Gemini Advanced and the like. They do not include API access,
and AmericanAI does not use website logins or session cookies or imitate a
provider's own app. See
[CONNECTING_AI_ACCOUNTS.md](CONNECTING_AI_ACCOUNTS.md).

No provider has been verified against its live service by the project's
automated tests; they are tested against local stand-ins.

## What happens when I hit a limit?

Today, in the application:

1. The message you sent fails, and the conversation shows why: a rate limit,
   an exhausted quota, a rejected key, and so on, with a retry time when the
   provider gave one.
2. The account is marked degraded or unavailable for a period: a rate limit
   for as long as the provider asked, an exhausted quota for an hour, a
   rejected key for several hours or until you enter a new one.
3. **Nothing switches automatically.** You pick another model or account and
   send again. The conversation so far goes with it.

Automatic continuation on another account, with a handover note so the next
model knows where the work stood, has been built and tested in the engine
for AI employees working on tasks. It is not connected to the application,
and it has never been tried against a real provider's limit. See
[../architecture/FAILOVER.md](../architecture/FAILOVER.md).

The limits in question are API limits. The rolling usage windows of chat
subscriptions do not apply, because subscriptions are not used.

The "Monthly limit" you can enter on an account does not block chat messages
at present.

## Where are my keys stored?

In **Windows Credential Manager**, under AmericanAI, one entry per account.

- They are not in the application's database, settings files or logs. The
  database records only that an account has a key.
- The application cannot show a saved key again; there is no function for it.
- Removing an account deletes its key.
- A key is sent only to the provider it belongs to, as part of each request.
- Limits you should know: any program running under your Windows user account
  can read Credential Manager entries, and the key passes through the
  application's window once, when you type it.

## Where are my conversations stored? Are they private?

In a database file on your computer
(`%APPDATA%\com.americanai.desktop\americanai.db`). It is not encrypted;
anyone with access to your Windows account can read it. Each message, with
the conversation before it, is sent to the provider of the model you chose
for that message, under that provider's terms. With a local model nothing
leaves the machine. The application has no telemetry code.

## Why does Analytics show $0.00 or "unknown cost"?

AmericanAI has no built-in price list. A request gets a cost only when the
model's price is known: because the provider reports prices (OpenRouter and
Together do), because the model is local (zero), or because you entered a
price on the AI Models screen. Otherwise the cost is recorded as unknown, not
as zero, and Analytics counts those requests separately.

A total of $0.00 with unknown-cost requests beside it means "not measured".
For Anthropic or OpenAI accounts used directly, expect unknown cost until you
enter prices. Your provider's billing page is the authoritative figure.

## Does it pick the best model for me?

No. You choose the account and model for each message. A model router that
scores models and explains its choice exists in the engine and is tested,
but the application does not use it yet. The Priority and Preferred model
settings on accounts are stored for it and have no effect today.

## What does the STOP button do?

It stops every reply in progress and refuses new requests until you resume.
The state survives a restart. A request already sent to a provider may still
be charged by the provider.

## Can the AI read my files or run commands?

No. In the application today a model can only reply with text in the
conversation.

## What is not built yet?

Everything that makes it an "AI company": companies, departments, AI
employees, projects, tasks, workflows, communication between agents, the
knowledge base, repositories and development tools, testing, the Bridge
network between computers, skills and the marketplace. These appear in the
navigation and open a page saying they are planned.

Engine code with automated tests exists for several of them (organisation,
tasks, agent runs with failover, memory, messaging, tools), unconnected to
the application. Others are partly written or not started. The exact state
of each is in [../architecture/INDEX.md](../architecture/INDEX.md).

Also not built: an installer or release to download, automatic updates,
versions for macOS or Linux, sign-in or sync between devices, and encryption
of the local database.

## Does it work on macOS or Linux?

It is developed and run on Windows only. Nothing has been built or tested
elsewhere.

## Something in this guide does not match the application

The application is changing daily and this guide was written from source
code on the date above. Trust the application, and treat the mismatch as a
documentation bug.

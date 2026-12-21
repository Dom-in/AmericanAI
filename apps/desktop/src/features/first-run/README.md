# The guided start

What a new owner sees first: three short steps that end in a chat with one
employee. `App` opens it on first launch while there is no company;
`/welcome` opens it again for as long as there is none. It can be skipped,
and it continues where it stopped after the app was closed.

1. **Connect an AI** (`ConnectStep.tsx`). One click connects. Accounts of the
   owner's own come first, then what was found on this computer, then the test
   provider, and a key last. Three ways are shown; the rest open with "More
   ways to connect". Each way says what it costs. A new key is tested and its
   models are listed at once; a connection that does not work is taken out
   again.
2. **What do you want help with?** (`GoalStep.tsx`). One box and examples.
3. **Your first employee** (`HireStep.tsx`). Name, job, AI and what always
   needs the owner's approval. "Change details" opens the full company wizard.

"Start" calls `simple_start_begin`, which creates the company and one employee
without tools, and opens `/chat/<employee>`. The chat opens with a fixed welcome and three
first jobs (`FirstJobs.tsx`); a click only fills the message box. The owner's goal
becomes the company's mission; it is never put in the message box.

**Without an AI** ("Go on without an AI", always shown on step 1) the company and the
employee are made all the same. Nothing answers: the chat says so, with one button,
"Connect an AI", which opens `/connect-ai/<employee>` (`ConnectAiPage.tsx`): step 1
again, then "Connect to <name>" calls `simple_start_connect`, and work that waited
goes on. A message sent before that waits; the chat's status line has the same one button.

**In practice mode** the first chat and the chat's header have "Connect a real AI", which opens
the same page. `simple_start_connect` replaces a fallback chain only when every model in it is
practice mode, as a new version of the chain; a real AI chosen before is never replaced.

**No model is called before the owner sends a message.** The key test asks the
service for its model list, which costs nothing.

## Rules

- Never show a way to connect that cannot answer in the chat.
- The owner's own Claude account comes first (`OwnAccount.tsx`). Signing in is
  Claude Code's own (`VendorSignIn`); the employee then answers through it. An
  API key inside Claude Code charges per use, so it does not count as the account.
- The owner's own ChatGPT plan is next (`OwnChatGpt.tsx`, "Continue with
  ChatGPT"). Never promise that a free account works. "Start" lets employees use
  the plan and says so first, because answering in the chat counts as work.
- When "Start" also changes the rules of a company that is already there
  (allowing the apps on this PC), the last step says so in one line.
- The test provider is always called practice mode, by that name, never by its
  model ids: it is not a real AI and never pretends to answer.
- Never fake an answer: without an AI the work waits.
- Progress is kept in local storage (`flow.ts`) and never holds a key.
- Every failure is a `Problem`: what happened, and one button that helps.
- Plain words only. `FirstRun.test.ts` checks every language for technical ones.

## Files

| File | What |
| --- | --- |
| `FirstRunScreen.tsx` | the app's real backend, dialogs, and what happens after "Start" |
| `FirstRun.tsx` | the steps and their state |
| `flow.ts` | the rules: steps, saved progress, what is offered |
| `actions.ts` | connecting and starting, with a backend that tests can replace |
| `parts.tsx`, `KeyForm.tsx` | language menu, problem note, one way to connect, the key form |
| `gate.ts` | whether the guided start still has to be shown |
| `extras.ts`, `backend.ts` | Discord presence and update checks, now chosen in Settings |
| `LanguageChoice.tsx`, `locale.ts` | the language list and switching |

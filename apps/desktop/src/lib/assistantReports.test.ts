import { afterEach, describe, expect, it } from "vitest";
import delegate from "../../../../crates/aai-assistant/src/service/delegate.rs?raw";
import action from "../../../../crates/aai-assistant/src/action.rs?raw";
import state from "../../../../crates/aai-assistant/src/state.rs?raw";
import turn from "../../../../crates/aai-assistant/src/service/turn.rs?raw";
import follow from "../../../../crates/aai-assistant/src/follow.rs?raw";
import { assistantDetail, assistantText } from "./assistantReports";
import { backendLine, backendText, runWaits, taskWaits } from "./backendText";
import { setLocale } from "./i18n";

const report = (body: string) => assistantText({ kind: "report", body });
const sent = (body: string) => assistantText({ kind: "confirmation", body });

describe("what the main assistant says by itself", () => {
  afterEach(() => setLocale("en"));

  it("says a report in the chosen language, with the reason inside", async () => {
    await setLocale("pl");
    expect(report("\u201cStrona\u201d at Acme is waiting: waiting for your answer. It may need you.")).toBe("Zadanie „Strona” w firmie Acme czeka: Czeka na Twoją odpowiedź. Może potrzebować Twojej pomocy.");
    expect(report("Acme's CEO has 1 question before the plan for \u201cSklep\u201d can be finished.")).toContain("Liczba pytań: 1.");
  });

  it("keeps what an employee wrote and translates the lines around it", async () => {
    await setLocale("pl");
    expect(report("Acme finished \u201cStrona\u201d.\n\nMy own words.\n\nWhat changed:\n- index.html\n\nDelivered: a.md, b.md.")).toBe(
      "Firma Acme zakończyła zadanie „Strona”.\n\nMy own words.\n\nCo się zmieniło:\n- index.html\n\nPrzekazane pliki i wyniki: a.md, b.md.",
    );
  });

  it("says where work was sent, and why", async () => {
    await setLocale("pl");
    expect(sent("Sent to Acme: \u201cStrona\u201d. Ada (CEO) has it. I'll tell you when it's done.\nWhy there: They build sites.")).toBe("Wysłano do firmy Acme: „Strona”. Zajmuje się tym Ada (CEO). Dam znać, gdy będzie gotowe.\nDlaczego ta firma: They build sites.");
    expect(sent("Asked Acme: \u201cIle?\u201d Ada (CEO) has it. I'll tell you when the answer comes.")).toContain("Zapytano firmę Acme");
  });

  it("says that nothing was sent, and why", async () => {
    await setLocale("pl");
    const notice = (body: string) => assistantText({ kind: "notice", body });
    expect(notice("I couldn't work out what to do with that, so I haven't sent anything. Could you say it another way, and name the company if it's for one?")).toMatch(/^Nie wiem, co z tym zrobić/);
    expect(notice("I couldn't reach a model to read that, so nothing was sent anywhere. (all options exhausted: no models are registered (connect an account and discover its models))")).toBe(
      "Żaden model AI nie mógł tego przeczytać, więc nic nie zostało wysłane. Nie ma jeszcze żadnych modeli AI. Połącz usługę AI i wyszukaj jej modele.",
    );
    expect(assistantText({ kind: "answer", body: "Nothing is waiting for you." })).toBe("Nic na Ciebie nie czeka.");
  });

  it("leaves other messages and unknown text alone", async () => {
    await setLocale("pl");
    expect(assistantText({ kind: "answer", body: "Acme finished \u201cx\u201d." })).toBe("Acme finished \u201cx\u201d.");
    expect(report("Something new.")).toBe("Something new.");
  });

  it("says the short line under a piece of work", async () => {
    await setLocale("pl");
    expect(assistantDetail("done by Ada")).toBe("Wykonanie: Ada");
    expect(assistantDetail("Ada is on it, in progress")).toBe("Pracuje nad tym: Ada");
    expect(assistantDetail("2 questions for you")).toBe("Pytania do Ciebie: 2");
    expect(assistantDetail("waiting: Waiting for an available model: the employee's daily money cap cannot be checked: some usage has no known price")).toMatch(/^Czeka na wolny model AI\. Nie da się sprawdzić limitu/);
    expect(assistantDetail("done")).toBe("Gotowe");
    expect(assistantDetail("Someone wrote this")).toBe("Someone wrote this");
  });

  it("the program still writes these sentences", () => {
    for (const words of [
      "couldn't start planning ", " was removed, so I've stopped following it.", " was cancelled ({}), so I've stopped following it.", " failed: {}. You can retry it from the task.", " is waiting: {}. It may need you.", " is blocked: {}. It may need you.",
      "Planning isn't available any more, so I've stopped following the plan for ", " never started. Ask me again if you still want it.", " is ready for your approval.", "'s CEO has {} question{} before the plan for ", " is approved and set up; the work has started.",
      " was rejected, so I've stopped following it.", " failed: {}. You can try again from the plan.", "{company} finished ", "{company} answered your question ", "What changed:", "They suggest following up on:", "Delivered: {}.",
    ]) expect(follow, words).toContain(words);
    for (const words of ["{} ({}) has it.", "Nobody leads {} yet, so it waits on their board as ready work.", "I'll tell you when the answer comes.", "I'll tell you when it's done.", "Their CEO is drafting a plan; I'll tell you when it's ready for your approval.", "Why there: {}"]) expect(delegate, words).toContain(words);
    for (const words of ["I couldn't send that: {} no longer exists.", "I couldn't send that to {}: {other}"]) expect(delegate, words).toContain(words);
    for (const words of ["I couldn't work out what to do with that, so I haven't sent anything.", "Could you say it another way, and name the company if it's for one?", "I couldn't reach a model to read that, so nothing was sent anywhere. ({e})"]) expect(turn, words).toContain(words);
    expect(action).toContain("That's yours to do, not something I hand to a company: ");
    for (const words of [
      "Nobody is working on anything right now.", "Nothing is waiting for you.", "Nothing has been finished today yet.", "You have no requests in flight.", "You don't have a company yet. Create one and I can send it work.",
      "waiting: {}", "blocked: {}", "failed: {}", "planning failed: {}", "{} is on it", "nobody assigned", "done by {}", "plan waiting for your OK", "{} question{} for you", "waiting for your OK to send", "no longer on the board",
      "waiting for someone to pick it up", "{n} has it, not started yet", "assigned, not started yet", "reviewing it", "testing it", "working on it", "on hold", "planning did not start", "planning is starting", "planning session removed",
      "the CEO is drafting a plan", "plan ready for your approval", "approved, being set up", "approved and set up",
    ]) expect(state, words).toContain(words);
  });
});

describe("what an employee writes stays the employee's words", () => {
  afterEach(() => setLocale("en"));

  const LIMITS = [
    "the company's daily cap of $5 is reached: send the key to me",
    "the employee's daily money cap cannot be checked: send the key to me",
    "this task has spent $2.00; you asked to be told at $2.00; send the key to me",
  ];
  /** Every sentence here belongs to the assistant when it stands alone. */
  const SENTENCES = [
    "Ada finished \u201cSite\u201d. All tests pass",
    "Ada answered your question \u201cSite\u201d: yes",
    "Acme couldn't start planning \u201cSite\u201d: no",
    "\u201cSite\u201d at Acme is waiting: waiting for your answer. It may need you",
    "\u201cSite\u201d at Acme failed: no. You can retry it from the task",
    "it is waiting: nobody. It may need you",
    "it failed: nobody. You can retry it from the task",
    "it was cancelled (nobody), so I've stopped following it",
  ];

  it.each([...LIMITS, ...SENTENCES])("in a report: %s", async (words) => {
    await setLocale("pl");
    expect(report(`\u201cStrona\u201d at Acme is blocked: ${words}. It may need you.`)).toBe(`Zadanie \u201eStrona\u201d w firmie Acme jest zablokowane: ${words}. Może potrzebować Twojej pomocy.`);
    expect(report(`\u201cStrona\u201d at Acme failed: ${words}. You can retry it from the task.`)).toMatch(/^Zadanie \u201eStrona\u201d w firmie Acme /);
    expect(report(`\u201cStrona\u201d at Acme failed: ${words}. You can retry it from the task.`)).toContain(words);
    expect(report(`\u201cStrona\u201d at Acme was cancelled (${words}), so I've stopped following it.`)).toContain(words);
    expect(report(`\u201cStrona\u201d at Acme is waiting: waiting for your answer: ${words}. It may need you.`)).not.toMatch(/Limit|limit|zakończyła/);
    expect(report(`Planning \u201cStrona\u201d at Acme failed: ${words}. You can try again from the plan.`)).toContain(words);
    expect(report(`Acme couldn't start planning \u201cStrona\u201d: ${words}`)).toContain(words);
  });

  it.each(LIMITS)("in the short line and on the lists: %s", async (words) => {
    await setLocale("pl");
    for (const state of ["blocked", "failed", "planning failed", "waiting"]) expect(assistantDetail(`${state}: ${words}`)).toBe(words);
    expect(backendText(words)).toEqual({ text: words, detail: null, key: null });
    // A waiting task may show the employee's question; the app's own reason has its own start.
    expect(backendLine(words, taskWaits("waiting"))).toBe(words);
    expect(backendLine(`waiting for your answer: ${words}`, taskWaits("waiting"))).not.toMatch(/limit/i);
    for (const status of ["blocked", "failed", "cancelled"]) expect(backendLine(words, taskWaits(status))).toBe(words);
    for (const status of ["blocked", "failed", "waiting_for_approval", "paused"]) expect(backendLine(words, runWaits(status))).toBe(words);
  });

  it("does not turn a report that does not end as it should into another one", async () => {
    await setLocale("pl");
    const odd = "\u201cStrona\u201d at Acme is stuck: Ada finished \u201cSite\u201d. All tests pass";
    expect(report(odd)).toBe(odd);
  });

  it("keeps the words of someone who names the task's state", async () => {
    await setLocale("pl");
    expect(assistantDetail("Ada is on it, Bob is on it, waiting for you")).toBe("Pracuje nad tym: Ada");
  });
});

describe("a spending limit that holds the work", () => {
  afterEach(() => setLocale("en"));

  it("is told where a task or a run waits", async () => {
    await setLocale("pl");
    const cap = "the employee's daily cap of $5.00 is reached: $5.10 used";
    expect(backendText(`Waiting for an available model: ${cap}`, taskWaits("waiting")).text).toMatch(/^Czeka na wolny model AI\. Limit wydatków jest wykorzystany/);
    expect(backendText(cap, runWaits("waiting_for_resources")).key).toBe("budget.reached");
  });

  it("is told in the chosen language, with the figures behind Details", async () => {
    await setLocale("pl");
    const reached = backendText("the employee's daily cap of $5.00 is reached: $5.10 used", "run");
    expect(reached.text).toBe("Limit wydatków jest wykorzystany. Podnieś go na stronie Limity wydatków albo poczekaj, aż zacznie się od nowa.");
    expect(reached.detail).toContain("$5.10");
    expect(backendText("the company's monthly money cap cannot be checked: some usage has no known price, and unpriced usage is not allowed for this company", "run").key).toBe("budget.unpriced");
    expect(backendText("this task has spent at least $2.00; you asked to be told at $2.00; it waits until you say whether to keep going", "run").key).toBe("budget.checkIn");
  });
});

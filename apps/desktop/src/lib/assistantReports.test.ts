import { afterEach, describe, expect, it } from "vitest";
import delegate from "../../../../crates/aai-assistant/src/service/delegate.rs?raw";
import follow from "../../../../crates/aai-assistant/src/follow.rs?raw";
import { assistantText } from "./assistantReports";
import { backendText } from "./backendText";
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

  it("leaves other messages and unknown text alone", async () => {
    await setLocale("pl");
    expect(assistantText({ kind: "answer", body: "Acme finished \u201cx\u201d." })).toBe("Acme finished \u201cx\u201d.");
    expect(report("Something new.")).toBe("Something new.");
  });

  it("the program still writes these sentences", () => {
    for (const words of [
      "couldn't start planning ", " was removed, so I've stopped following it.", " was cancelled ({}), so I've stopped following it.", " failed: {}. You can retry it from the task.", " is waiting: {}. It may need you.", " is blocked: {}. It may need you.",
      "Planning isn't available any more, so I've stopped following the plan for ", " never started. Ask me again if you still want it.", " is ready for your approval.", "'s CEO has {} question{} before the plan for ", " is approved and set up; the work has started.",
      " was rejected, so I've stopped following it.", " failed: {}. You can try again from the plan.", "{company} finished ", "{company} answered your question ", "What changed:", "They suggest following up on:", "Delivered: {}.",
    ]) expect(follow, words).toContain(words);
    for (const words of ["{} ({}) has it.", "Nobody leads {} yet, so it waits on their board as ready work.", "I'll tell you when the answer comes.", "I'll tell you when it's done.", "Their CEO is drafting a plan; I'll tell you when it's ready for your approval.", "Why there: {}"]) expect(delegate, words).toContain(words);
  });
});

describe("a spending limit that holds the work", () => {
  afterEach(() => setLocale("en"));

  it("is told in the chosen language, with the figures behind Details", async () => {
    await setLocale("pl");
    const reached = backendText("the employee's daily cap of $5.00 is reached: $5.10 used");
    expect(reached.text).toBe("Limit wydatków jest wykorzystany. Podnieś go na stronie Limity wydatków albo poczekaj, aż zacznie się od nowa.");
    expect(reached.detail).toContain("$5.10");
    expect(backendText("the company's monthly money cap cannot be checked: some usage has no known price, and unpriced usage is not allowed for this company").key).toBe("budget.unpriced");
    expect(backendText("this task has spent at least $2.00; you asked to be told at $2.00; it waits until you say whether to keep going").key).toBe("budget.checkIn");
  });
});

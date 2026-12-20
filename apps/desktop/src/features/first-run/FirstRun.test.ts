/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered in actions and flow.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { LOCALES, setLocale, t } from "@/lib/i18n";
import type { StartBackend } from "./actions";
import { FIRST_JOBS, FirstJobs, jobText } from "./FirstJobs";
import { FirstRun, type FirstRunProps } from "./FirstRun";
import { option as model, probe, service, signIn } from "./fixtures.test-data";
import { EMPTY_PROGRESS, SHOWN_CHOICES, accountOption } from "./flow";
import { appLocaleAdapter } from "./locale";
import { OwnAccount } from "./OwnAccount";
import type { Progress } from "./types";

const never = () => {
  throw new Error("rendering must call nothing");
};
const backend: StartBackend = { addAccount: never, removeAccount: never, discover: never, models: never, begin: never };
const render = (patch: Partial<FirstRunProps> = {}) =>
  renderToStaticMarkup(
    createElement(
      MemoryRouter,
      null,
      createElement(FirstRun, {
        backend,
        locale: appLocaleAdapter(),
        models: [],
        probes: [],
        looking: false,
        catalog: [service("open_router")],
        onRefresh: never,
        onFreeKey: never,
        onOther: never,
        onStarted: never,
        onSkip: never,
        ...patch,
      }),
    ),
  );
const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&#x27;/g, "'").replace(/&quot;/g, '"');
const ways = (html: string) => [...html.matchAll(/class="start-way"[\s\S]*?<strong>(.*?)<\/strong>/g)].map((m) => m[1]);
const at = (step: Progress["step"], patch: Partial<Progress> = {}): Progress => ({ ...EMPTY_PROGRESS, step, pick: { accountId: "a", modelId: "m" }, ...patch });

afterEach(() => setLocale("en"));

describe("step 1, connect", () => {
  it("offers practice mode and a key when nothing was found, and says what each costs", () => {
    const html = render();
    expect(ways(html)).toEqual(["Just look around", "I have an API key"]);
    const text = textOf(html);
    expect(text).toContain("It's not a real AI: the replies are made up");
    expect(text).toContain("Most services charge you for each use");
    expect(text).toContain("Step 1 of 3");
  });

  it("puts accounts first, then this computer, shows three ways and keeps the key last", () => {
    const html = render({ accounts: [{ id: "x", render: () => createElement("div", null, "ACCOUNT CARD") }], probes: [probe("ollama"), probe("lm_studio")] });
    const text = textOf(html);
    expect(html.match(/<li>/g)).toHaveLength(SHOWN_CHOICES);
    expect(text.indexOf("ACCOUNT CARD")).toBeLessThan(text.indexOf("Use Ollama"));
    expect(ways(html)).toEqual(["Use Ollama", "Use LM Studio"]);
    expect(text).toContain("More ways to connect");
  });

  it("offers an account that is already connected with one click, and its cost", () => {
    const text = textOf(render({ models: [model("m", "a", "local")] }));
    expect(text).toContain("Use Account a");
    expect(text).toContain("Runs on this computer, with no charge per message");
  });

  it("says what to do about a server without models", () => {
    expect(textOf(render({ probes: [probe("ollama", { models: [] })] }))).toContain("Download one in Ollama");
  });

  it("has no sign-in button as long as there is no account card", () => {
    expect(textOf(render())).not.toMatch(/Claude|ChatGPT|sign in|coming soon/i);
  });

  it("comes back here when the chosen AI is gone", () => {
    expect(textOf(render({ initialProgress: at("hire") }))).toContain("Connect an AI");
  });
});

describe("step 2, what is needed", () => {
  it("is one box and four examples, and says nothing is sent", () => {
    const html = render({ initialProgress: at("goal") });
    expect(html.match(/<textarea/g)).toHaveLength(1);
    expect(html.match(/class="start-example"/g)).toHaveLength(4);
    expect(textOf(html)).toContain("Nothing is sent yet");
  });
});

describe("step 3, the employee", () => {
  const hire = (patch: Partial<Progress> = {}) => render({ models: [model("m", "a")], initialProgress: at("hire", { goal: "Plan my week", ...patch }) });

  it("shows who, with which AI, what it costs and what needs a permission, on one card", () => {
    const text = textOf(hire());
    for (const part of ["Alex", "Planner", "Model m (Account a)", "The service charges you for each use", "needs your permission first", "Nothing is sent until you press Send"]) expect(text).toContain(part);
    expect(hire()).not.toContain("<input");
  });

  it("keeps what the owner changed", () => {
    expect(textOf(hire({ name: "Ola", title: "Coach" }))).toMatch(/Ola Coach/);
  });
});

describe("the owner's own Claude account", () => {
  const own = accountOption(signIn(), "your account")!;

  it("is one click once it is signed in, and says what it costs", () => {
    const html = render({ accounts: [{ id: "claude-code", render: (use) => createElement(OwnAccount, { agentId: "claude-code", title: null, option: own, onUse: use }) }], models: [own] });
    expect(ways(html)).toEqual(["Use your Claude account", "Just look around", "I have an API key"]);
    expect(textOf(html)).toContain("Uses your own plan, within its limits");
  });

  it("says on the card what Start allows", () => {
    const text = textOf(render({ models: [own], initialProgress: at("hire", { pick: { accountId: own.account_id, modelId: own.model_id }, goal: "Plan my week" }) }));
    expect(text).toContain("Answers with Claude (your account)");
    expect(text).toContain("With Start you let the Claude Code app write Alex's answers in this chat");
    expect(textOf(render({ models: [model("m", "a")], initialProgress: at("hire") }))).not.toContain("With Start you let");
  });
});

describe("every step", () => {
  it("has the language at the top and a way out", () => {
    for (const step of ["connect", "goal", "hire"] as const) {
      const html = render({ models: [model("m", "a")], initialProgress: at(step) });
      for (const l of LOCALES) expect(html).toContain(`>${l.name}</option>`);
      expect(textOf(html)).toContain("Skip for now");
    }
  });

  it("shows a problem with one button that helps", () => {
    for (const fix of ["retry", "look_again", "other_key", "other_ai", "more_ways"] as const) {
      const html = render({ initialProblem: { title: "It failed", detail: "Because", fix } });
      const note = /role="alert">([\s\S]*?)<\/button>/.exec(html.slice(html.indexOf("start-problem")))?.[1] ?? "";
      expect(textOf(note)).toContain("It failed");
      expect(note.match(/<button/g)).toHaveLength(1);
      expect(textOf(note)).toContain(t(`firstRun.fix.${fix}`));
    }
  });

  it.each(LOCALES.map((l) => l.code))("uses no technical words in %s", async (code) => {
    await setLocale(code);
    const text = ["connect", "goal", "hire"].map((step) => textOf(render({ models: [model("m", "a")], initialProgress: at(step as Progress["step"]) }))).join(" ");
    expect(text).not.toMatch(/gateway|base url|endpoint|provider|\bgrant\b|staffing|firstRun\./i);
  });
});

describe("the first chat", () => {
  const starter = { employeeId: "e", employee: "Alex", title: "Planner", goal: "Plan my week", demo: false };
  const jobs = (demo = false) => textOf(renderToStaticMarkup(createElement(FirstJobs, { starter: { ...starter, demo }, onChoose: never })));

  it("opens with a welcome from the app and three ways to begin", () => {
    const text = jobs();
    expect(text).toContain("Hi, I'm Alex");
    expect(text).toContain("written by the app");
    expect(text).toContain("A choice only fills the message box");
    for (const j of FIRST_JOBS) expect(text).toContain(t(`firstRun.job.${j}.label`));
    expect(FIRST_JOBS).toHaveLength(3);
    expect(text).not.toContain("practice mode");
    expect(jobs(true)).toContain("practice mode");
  });

  it("builds each job from the owner's own words", () => {
    expect(jobText("questions", " Plan my week ")).toBe(`Plan my week\n\n${t("firstRun.job.questions.text")}`);
    expect(jobText("plan", "")).toBe(t("firstRun.job.plan.text"));
  });
});

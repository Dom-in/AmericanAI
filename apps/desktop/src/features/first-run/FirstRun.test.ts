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
import { costNote } from "./ConnectStep";
import { FIRST_JOBS, FirstJobs, jobText } from "./FirstJobs";
import { FirstRun, type FirstRunProps } from "./FirstRun";
import { HireStep } from "./HireStep";
import { model as raw, option as model, plan, probe, service, signIn } from "./fixtures.test-data";
import { EMPTY_PROGRESS, SHOWN_CHOICES, accountOption, withPlans } from "./flow";
import { appLocaleAdapter } from "./locale";
import { OwnAccount } from "./OwnAccount";
import type { Progress } from "./types";

const never = () => {
  throw new Error("rendering must call nothing");
};
const backend: StartBackend = { addAccount: never, removeAccount: never, discover: never, models: never, begin: never, connect: never, allowPlan: never };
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
    expect(ways(html)).toEqual(["Just look around", "I have an API key", "Go on without an AI"]);
    const text = textOf(html);
    expect(text).toContain("It's not a real AI and doesn't answer your messages");
    expect(text).not.toContain("made up");
    expect(text).toContain("Most services charge you for each use");
    expect(text).toContain("Step 1 of 3");
  });

  it("puts accounts first, then this computer, shows three ways and keeps the key last", () => {
    const html = render({ accounts: [{ id: "x", render: () => createElement("div", null, "ACCOUNT CARD") }], probes: [probe("ollama"), probe("lm_studio")] });
    const text = textOf(html);
    expect(html.match(/<li>/g), "and going on without an AI, always").toHaveLength(SHOWN_CHOICES + 1);
    expect(text.indexOf("ACCOUNT CARD")).toBeLessThan(text.indexOf("Use Ollama"));
    expect(ways(html)).toEqual(["Use Ollama", "Use LM Studio", "Go on without an AI"]);
    expect(text).toContain("More ways to connect");
  });

  it("offers an account that is already connected with one click, and its cost", () => {
    const text = textOf(render({ models: [model("m", "a", "local")] }));
    expect(text).toContain("Use Account a");
    expect(text).toContain("Runs on this computer, with no charge per message");
  });

  it("says a server at an address of the owner's may charge, without claiming it does or calling it free", async () => {
    const text = textOf(render({ models: [model("m", "a", "may_charge")] }));
    expect(text).toContain("Model m. A server at an address you gave. The AI service there may charge for each use.");
    for (const { code } of LOCALES) {
      await setLocale(code);
      expect(costNote({ cost: "may_charge" })).not.toBe(costNote({ cost: "metered" }));
      expect(costNote({ cost: "may_charge" })).not.toBe(costNote({ cost: "local" }));
    }
  });

  it("never calls a custom server on this computer simply free: it may pass requests on to a paid service", () => {
    const text = textOf(render({ models: [model("m", "a", "local_server")] }));
    expect(text).toContain("Model m. A server on this computer. It costs nothing per message unless it passes requests on to a paid AI service.");
    expect(text).not.toContain("Runs on this computer, with no charge per message");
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

describe("without an AI", () => {
  const later = (patch: Partial<Progress> = {}) => textOf(render({ models: [model("m", "a")], initialProgress: at("hire", { pick: null, later: true, goal: "Plan my week", ...patch }) }));

  it("still makes the company and the employee, whose work waits, and says so", () => {
    const text = later();
    expect(text).toContain("Your first employee");
    expect(text).toContain("No AI yet. Work waits until you connect one.");
    expect(text).toContain("Your employee can answer once you connect an AI");
    expect(text).not.toMatch(/costs nothing|charges you|Nothing is sent until/i);
  });

  it("offers no AI as a choice next to the connected ones, and practice mode once, by its name", () => {
    const models = [model("m", "a"), model("mock-fast", "t", "test_only"), model("mock-smart", "t", "test_only")];
    const html = renderToStaticMarkup(createElement(MemoryRouter, null, createElement(HireStep, { name: "Alex", title: "Planner", company: "Mine", model: null, models, busy: false, initialDetails: true, onChange: never, onModel: never, onStart: never, onBack: never })));
    const options = [...html.matchAll(/<option[^>]*>(.*?)<\/option>/g)].map((m) => m[1]);
    expect(options).toEqual(["Model m · Account a", "Practice mode (not a real AI)", "No AI yet: connect one later"]);
    expect(html).toMatch(/<option value="later" selected="">/);
  });

  it("is never offered when connecting an AI for an employee", () => {
    const html = render({ connectFor: { employeeId: "e", name: "Ola", onConnected: never } });
    expect(ways(html)).not.toContain("Go on without an AI");
    const text = textOf(html);
    expect(text).toContain("Connect an AI for Ola");
    expect(text).toContain("Not now");
    expect(text).not.toContain("Step 1 of 3");
  });

  it("offers practice mode only to an employee not already in it", () => {
    const fresh = ways(render({ connectFor: { employeeId: "e", name: "Ola", onConnected: never } }));
    const practising = ways(render({ connectFor: { employeeId: "e", name: "Ola", practice: true, onConnected: never } }));
    expect(fresh.some((w) => w === "Just look around")).toBe(true);
    expect(practising.some((w) => w === "Just look around")).toBe(false);
  });

  it("asks to connect the chosen AI to the employee, with one button", () => {
    const html = render({ models: [model("m", "a")], connectFor: { employeeId: "e", name: "Ola", onConnected: never }, initialProgress: at("connect") });
    const text = textOf(html);
    expect(text).toContain("Ola can answer with this AI");
    expect(text).toContain("Model m (Account a)");
    expect(html.match(/btn-primary/g)).toHaveLength(1);
    expect(text).toContain("Connect to Ola");
  });
});

describe("practice mode", () => {
  it("has its plain name on the card, never the model's", () => {
    const html = render({ models: [model("mock-fast", "t", "test_only")], initialProgress: at("hire", { pick: { accountId: "t", modelId: "mock-fast" } }) });
    const text = textOf(html);
    expect(text).toContain("Uses practice mode until you connect a real AI");
    expect(text).not.toContain("mock");
  });
});

describe("step 2, what is needed", () => {
  it("is one box and four examples, and says nothing is sent", () => {
    const html = render({ initialProgress: at("goal") });
    expect(html.match(/<textarea/g)).toHaveLength(1);
    expect(html.match(/class="start-example"/g)).toHaveLength(4);
    expect(textOf(html)).toContain("Nothing is sent yet");
  });

  it("does not show the question twice: the box's label is read out, not shown", () => {
    const html = render({ initialProgress: at("goal") });
    expect(html).toMatch(/<label class="sr-only" for="[^"]+">What you want help with<\/label>/);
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
    expect(ways(html)).toEqual(["Use your Claude account", "Just look around", "I have an API key", "Go on without an AI"]);
    expect(textOf(html)).toContain("Uses your own plan, within its limits");
  });

  it("says on the card what Start allows", () => {
    const text = textOf(render({ models: [own], initialProgress: at("hire", { pick: { accountId: own.account_id, modelId: own.model_id }, goal: "Plan my week" }) }));
    expect(text).toContain("Answers with Claude (your account)");
    expect(text).toContain("With Start you let the Claude Code app write Alex's answers in this chat");
    expect(textOf(render({ models: [model("m", "a")], initialProgress: at("hire") }))).not.toContain("With Start you let");
  });
});

describe("what Start says it allows", () => {
  const own = accountOption(signIn(), "your account")!;
  const atHire = (m: typeof own, companies: FirstRunProps["companies"] = []) => textOf(render({ models: [m], companies, initialProgress: at("hire", { pick: { accountId: m.account_id, modelId: m.model_id }, goal: "Plan my week", company: "Northwind" }) }));
  const company = (name: string, allowed_tools: string[]) => ({ name, policy: { allowed_tools } }) as NonNullable<FirstRunProps["companies"]>[number];

  it("names the change to a company that is already there, and only then", () => {
    expect(atHire(own, [company("Northwind", [])])).toContain("Start also lets its employees use outside apps like Claude Code");
    expect(atHire(own, [company("Northwind", ["external_agent.run"]), company("Other", [])])).not.toContain("outside apps");
    expect(atHire(model("m", "a"), [company("Northwind", [])])).not.toContain("outside apps");
  });

  it("waits with Start while the companies are not known, where it could change their rules", () => {
    const start = (m: typeof own, props: Partial<FirstRunProps>) => {
      const html = render({ models: [m], initialProgress: at("hire", { pick: { accountId: m.account_id, modelId: m.model_id }, goal: "Plan my week" }), ...props });
      return { off: /<button[^>]*type="submit"[^>]*>/.exec(html)![0].includes("disabled"), text: textOf(html) };
    };
    const loading = start(own, {});
    expect(loading.off).toBe(true);
    expect(loading.text).toContain("Checking which companies you already have");
    const failed = start(own, { onCompanies: () => {} });
    expect(failed.off).toBe(true);
    expect(failed.text).toContain("Your companies could not be loaded");
    expect(start(own, { companies: [] }).off).toBe(false);
    expect(start(model("m", "a"), {}).off).toBe(false);
  });

  it("asks for the ChatGPT plan where employees may not use it yet", () => {
    const [asks] = withPlans([raw("gpt", "chatgpt")], [plan("chatgpt")]);
    expect(atHire(asks!)).toContain("With Start you let your employees use your ChatGPT plan");
    expect(atHire(asks!), "that is about a vendor's app").not.toContain("app write");
    const [allowed] = withPlans([raw("gpt", "chatgpt")], [plan("chatgpt", { background_use: true })]);
    expect(atHire(allowed!)).not.toContain("With Start");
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
  const starter = { employeeId: "e", employee: "Alex", title: "Planner", goal: "Plan my week", demo: false, noAi: false };
  const html = (patch: Partial<typeof starter> = {}) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(FirstJobs, { starter: { ...starter, ...patch }, onChoose: never })));
  const jobs = (demo = false) => textOf(html({ demo }));

  it("opens with a welcome from the app and three ways to begin", () => {
    const text = jobs();
    expect(text).toContain("Hi, I'm Alex");
    expect(text).toContain("written by the app");
    expect(text).toContain("A choice only fills the message box");
    for (const j of FIRST_JOBS) expect(text).toContain(t(`firstRun.job.${j}.label`));
    expect(FIRST_JOBS).toHaveLength(3);
    expect(text).not.toContain("practice mode");
    expect(jobs(true)).toContain("practice mode");
    expect(text, "the goal is not put in the message box").not.toContain("is in the message box");
  });

  it("without an AI, says so and has one button: connect one", () => {
    const page = html({ noAi: true });
    expect(textOf(page)).toContain("I don't have an AI yet");
    expect(page.match(/<a /g)).toHaveLength(1);
    expect(page).toContain('href="/connect-ai/e"');
    expect(page).not.toContain("start-job");
  });

  it("in practice mode, also offers to connect a real AI", () => {
    expect(html()).not.toContain('href="/connect-ai/e"');
    const page = html({ demo: true });
    expect(page).toContain('href="/connect-ai/e"');
    expect(textOf(page)).toContain("Connect a real AI");
    expect(page, "the first jobs stay").toContain("start-job");
  });

  it("builds each job from the owner's own words", () => {
    expect(jobText("questions", " Plan my week ")).toBe(`Plan my week\n\n${t("firstRun.job.questions.text")}`);
    expect(jobText("plan", "")).toBe(t("firstRun.job.plan.text"));
  });
});

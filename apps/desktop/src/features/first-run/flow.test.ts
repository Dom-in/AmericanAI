import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "@/lib/i18n";
import { clearStarter, saveStarter, starterFor } from "@/lib/starter";
import { model as raw, option as model, plan, probe, service, signIn } from "./fixtures.test-data";
import { accountOption, EMPTY_PROGRESS, clearProgress, emptyServers, exampleOf, findPick, hasProgress, keyServices, loadProgress, localChoices, planOption, readyChoices, saveProgress, serviceOfKey, withPlans } from "./flow";

const kept = new Map<string, string>();
beforeEach(() => {
  kept.clear();
  vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => void kept.set(k, v), removeItem: (k: string) => void kept.delete(k) });
});
afterEach(() => vi.unstubAllGlobals());

describe("where the owner left off", () => {
  it("comes back after a restart, and is gone when finished", () => {
    expect(hasProgress()).toBe(false);
    const p = { ...EMPTY_PROGRESS, step: "hire" as const, pick: { accountId: "a", modelId: "m" }, goal: "maile", name: "Ola" };
    saveProgress(p);
    expect(loadProgress()).toEqual(p);
    clearProgress();
    expect(loadProgress()).toEqual(EMPTY_PROGRESS);
  });

  it("starts at the first step when what was kept cannot be used", () => {
    for (const bad of ["not json", "{}", '{"step":"company"}', "null"]) {
      kept.set("aai.first-run.progress", bad);
      expect(loadProgress().step).toBe("connect");
    }
    saveProgress({ ...EMPTY_PROGRESS, step: "hire", goal: "keep my words" });
    expect(loadProgress()).toMatchObject({ step: "connect", goal: "keep my words" });
  });

  it("keeps the step of an owner who goes on without an AI", () => {
    saveProgress({ ...EMPTY_PROGRESS, step: "hire", later: true, goal: "plan" });
    expect(loadProgress()).toMatchObject({ step: "hire", later: true, pick: null });
    saveProgress({ ...EMPTY_PROGRESS, step: "hire", later: true, pick: { accountId: "a", modelId: "m" } });
    expect(loadProgress(), "a chosen AI wins").toMatchObject({ later: false });
  });
});

describe("what is offered", () => {
  it("is the best model of each account, never the practice mode as a real AI", () => {
    const list = [model("best", "a"), model("second", "a"), model("demo", "mock", "test_only"), model("llama", "b", "local")];
    expect(readyChoices(list).map((m) => m.model_id)).toEqual(["best", "llama"]);
  });

  it("is a local server only when it can answer and is not connected yet", () => {
    const probes = [probe("ollama"), probe("lm_studio", { models: [] }), probe("ollama", { reachable: false }), probe("ollama", { existing_account_ids: ["x"] })];
    expect(localChoices(probes)).toEqual([probes[0]]);
    expect(emptyServers(probes)).toEqual([probes[1]]);
  });

  it("is a service only when a key is all it needs", () => {
    const list = [service("open_ai"), service("custom"), service("ollama", { local: true }), service("azure_foundry", { default_base_url: null }), service("bedrock", { default_base_url: "https://x.{region}.y" }), service("free", { requires_api_key: false })];
    expect(keyServices(list).map((d) => d.kind)).toEqual(["open_ai"]);
  });

  it("recognises only keys whose start the provider documents", () => {
    expect(serviceOfKey(" sk-or-v1-abc")).toBe("open_router");
    expect(serviceOfKey("sk-ant-abc")).toBe("anthropic");
    expect(serviceOfKey("sk-abc")).toBeNull();
  });

  it("finds the chosen AI, or says it is gone", () => {
    const list = [model("m", "a")];
    expect(findPick(list, { accountId: "a", modelId: "m" })).toBe(list[0]);
    expect(findPick(list, { accountId: "b", modelId: "m" })).toBeNull();
    expect(findPick(list, null)).toBeNull();
  });

  it("gives an example its own job, and everything else the general one", () => {
    const text = (e: string) => t(`firstRun.example.${e}`);
    expect(exampleOf(`${t("firstRun.example.plan")}, please`, text)).toBe("plan");
    expect(exampleOf("fix my bike", text)).toBe("other");
  });
});

describe("the owner's own account", () => {
  it("is an AI to answer with once signed in on a plan", () => {
    expect(accountOption(signIn(), "your account")).toMatchObject({ display_name: "Claude", cost: "plan", ai: { kind: "agent", agent_id: "claude-code" } });
    expect(accountOption(signIn({ account: { state: "signed_in", billing: "not_reported", ends_at: null } }), "")).not.toBeNull();
  });

  it("is not offered while signing in, signed out, switched off or charged per use", () => {
    const no: Parameters<typeof signIn>[0][] = [{ in_use: false }, { account: { state: "signed_out" } }, { account: { state: "unknown" } }, { running: { via: "browser", until: "" } }, { account: { state: "signed_in", billing: "api_key", ends_at: null } }];
    for (const patch of no) expect(accountOption(signIn(patch), ""), JSON.stringify(patch)).toBeNull();
    expect(accountOption(undefined, "")).toBeNull();
  });

  it("is listed by its own card, not a second time", () => {
    expect(readyChoices([accountOption(signIn(), "")!, model("m", "a")]).map((m) => m.model_id)).toEqual(["m"]);
  });
});

describe("the owner's ChatGPT plan", () => {
  const models = [raw("gpt", "plan", "plan"), raw("gpt", "other-plan", "plan"), raw("m", "key")];

  it("is said to be a plan, not a charge for each use, and asks before employees use it", () => {
    const options = withPlans(models, [plan("plan"), plan("other-plan", { active: false })]);
    expect(options.map((m) => [m.account_id, m.cost, m.asks_plan ?? false])).toEqual([["plan", "plan", true], ["key", "metered", false]]);
    expect(withPlans(models, [plan("plan", { background_use: true })])[0]!.asks_plan).toBe(false);
    expect(readyChoices(options).map((m) => m.account_id), "listed by its own card").toEqual(["key"]);
  });

  it("is a way to connect only when OpenAI lets it work", () => {
    const use = (p: ReturnType<typeof plan>[]) => planOption(withPlans(models, p), p)?.account_id ?? null;
    expect(use([plan("plan")])).toBe("plan");
    for (const state of ["limit_reached", "not_eligible", "refused_here", "plan_not_allowed", "signed_out", "problem"] as const) expect(use([plan("plan", { state })])).toBeNull();
    expect(use([plan("without-models")])).toBeNull();
    expect(use([])).toBeNull();
  });
});

describe("what the chat is handed", () => {
  it("belongs to one employee and goes with the first message", () => {
    const s = { employeeId: "c1", employee: "Alex", title: "Writer", goal: "a post", demo: false, noAi: true };
    saveStarter(s);
    expect(starterFor("c2")).toBeNull();
    expect(starterFor("c1")).toEqual(s);
    clearStarter("c2");
    expect(starterFor("c1")).toEqual(s);
    clearStarter("c1");
    expect(starterFor("c1")).toBeNull();
  });
});

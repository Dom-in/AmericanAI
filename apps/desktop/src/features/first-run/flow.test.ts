import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { t } from "@/lib/i18n";
import { clearStarter, saveStarter, starterFor } from "@/lib/starter";
import { model, probe, service } from "./fixtures.test-data";
import { EMPTY_PROGRESS, clearProgress, emptyServers, exampleOf, findPick, hasProgress, keyServices, loadProgress, localChoices, readyChoices, saveProgress, serviceOfKey } from "./flow";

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

describe("what the chat is handed", () => {
  it("belongs to one conversation and goes with the first message", () => {
    const s = { conversationId: "c1", employee: "Alex", title: "Writer", goal: "a post" };
    saveStarter(s);
    expect(starterFor("c2")).toBeNull();
    expect(starterFor("c1")).toEqual(s);
    clearStarter("c2");
    expect(starterFor("c1")).toEqual(s);
    clearStarter("c1");
    expect(starterFor("c1")).toBeNull();
  });
});

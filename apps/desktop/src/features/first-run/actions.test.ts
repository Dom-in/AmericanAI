/** What each button of the guided start does, and every way it can go wrong. */
import { describe, expect, it, vi } from "vitest";
import { AppError } from "@/lib/api";
import type { RunStatusLine } from "@/lib/api-run-status";
import { attach, begin, carryOn, connectDemo, connectKey, connectLocal, type Outcome, type StartBackend } from "./actions";
import { account, model, probe, service } from "./fixtures.test-data";
import { modelOption } from "./flow";

const failure = (code: "provider" | "invalid" | "internal", provider_kind: "auth" | "network" | "server" | null = null) => new AppError({ code, message: "said so", provider_kind, retry_after_secs: null });

function backend(patch: Partial<StartBackend> = {}): StartBackend {
  return {
    addAccount: vi.fn(async () => account("new")),
    removeAccount: vi.fn(async () => null),
    discover: vi.fn(async () => ({ account_id: "new", models_found: 1 })),
    models: vi.fn(async () => [model("other", "old"), model("best", "new"), model("next", "new")]),
    begin: vi.fn(async () => ({ company_id: "co", employee_id: "e" })),
    allowPlan: vi.fn(async () => null),
    connect: vi.fn(async () => null),
    ...patch,
  };
}
const problem = <T,>(o: Outcome<T>) => {
  if (o.ok) throw new Error("expected a problem");
  return o.problem;
};
const request = { company_id: null, company_name: "My company", employee_name: "Alex", employee_title: "Writer", goal: "posts", ai: { kind: "model" as const, account_id: "new", model_id: "best" } };

describe("connecting", () => {
  it("adds the account, lists its models and takes the best one", async () => {
    const b = backend();
    expect(await connectKey(b, service("open_router"), "  key  ")).toEqual({ ok: true, value: { accountId: "new", modelId: "best" } });
    expect(b.addAccount).toHaveBeenCalledWith({ provider: "open_router", display_name: "OpenRouter", api_key: "key" });
    expect(b.removeAccount).not.toHaveBeenCalled();
    expect(b.begin, "connecting starts nothing").not.toHaveBeenCalled();
  });

  it("connects a local server at the address it answered on, without a key", async () => {
    const b = backend();
    await connectLocal(b, probe("ollama"));
    expect(b.addAccount).toHaveBeenCalledWith({ provider: "ollama", display_name: "Ollama", base_url: "http://127.0.0.1:11434" });
  });

  it.each([
    ["auth", "other_key"],
    ["network", "retry"],
    ["server", "more_ways"],
  ] as const)("says what happened on a %s failure, offers one fix and leaves no account behind", async (kind, fix) => {
    const b = backend({ discover: vi.fn(async () => Promise.reject(failure("provider", kind))) });
    const p = problem(await connectKey(b, service("open_router"), "secret-key"));
    expect(p.title).toContain("OpenRouter");
    expect(p.detail).not.toBe("");
    expect(p.fix).toBe(fix);
    expect(JSON.stringify(p)).not.toContain("secret-key");
    expect(b.removeAccount).toHaveBeenCalledWith("new");
  });

  it("does not go on with an account that has no model to chat with", async () => {
    const b = backend({ models: async () => [model("other", "old")] });
    expect(problem(await connectLocal(b, probe("ollama"))).fix).toBe("look_again");
    expect(b.removeAccount).toHaveBeenCalledWith("new");
  });

  it("tells the owner when the failed account could not be removed", async () => {
    const b = backend({ models: async () => [], removeAccount: async () => Promise.reject(failure("internal")) });
    expect(problem(await connectLocal(b, probe("ollama"))).detail).toContain("stays in your list");
  });

  it("uses the practice mode that is already there", async () => {
    const b = backend();
    expect(await connectDemo(b, [modelOption(model("demo", "mock", "test_only"))], "Practice")).toEqual({ ok: true, value: { accountId: "mock", modelId: "demo" } });
    expect(b.addAccount).not.toHaveBeenCalled();
  });
});

describe("starting", () => {
  it("creates what the first chat needs", async () => {
    expect(await begin(backend(), request)).toMatchObject({ ok: true, value: { employee_id: "e" } });
  });

  it("lets employees use the ChatGPT plan first, and only when Start said so", async () => {
    const b = backend();
    await begin(b, request);
    expect(b.allowPlan).not.toHaveBeenCalled();
    await begin(b, request, "plan");
    expect(b.allowPlan).toHaveBeenCalledExactlyOnceWith("plan", true);
    const refused = backend({ allowPlan: vi.fn(async () => Promise.reject(failure("internal"))) });
    expect(problem(await begin(refused, request, "plan")).fix).toBe("retry");
    expect(refused.begin, "an employee who may not answer is not made").not.toHaveBeenCalled();
    expect(refused.allowPlan, "nothing was allowed, so nothing is taken back").toHaveBeenCalledTimes(1);
  });

  it("takes the plan back when nobody was started, and says so when it cannot", async () => {
    const failed = async () => Promise.reject(failure("internal"));
    const b = backend({ begin: failed });
    expect(problem(await begin(b, request, "plan")).detail).not.toContain("ChatGPT");
    expect(vi.mocked(b.allowPlan).mock.calls).toEqual([["plan", true], ["plan", false]]);
    const stuck = backend({ begin: failed, allowPlan: async (_id, on) => (on ? null : failed()) });
    expect(problem(await begin(stuck, request, "plan")).detail).toContain("could not be taken back");
  });

  it("offers another AI when this one went away, and another try otherwise", async () => {
    expect(problem(await begin(backend({ begin: async () => Promise.reject(failure("invalid")) }), request)).fix).toBe("other_ai");
    expect(problem(await begin(backend({ begin: async () => Promise.reject(failure("internal")) }), request)).fix).toBe("retry");
  });
});

describe("connecting an AI for an employee made without one", () => {
  const ai = { kind: "model" as const, account_id: "new", model_id: "best" };

  it("gives it to that employee, and calls nothing else", async () => {
    const b = backend();
    expect(await attach(b, "e", ai)).toEqual({ ok: true, value: null });
    expect(b.connect).toHaveBeenCalledWith("e", ai);
    expect(b.begin).not.toHaveBeenCalled();
    expect(b.allowPlan).not.toHaveBeenCalled();
  });

  it("lets employees use the ChatGPT plan first when asked, and stops when that fails", async () => {
    const b = backend();
    await attach(b, "e", ai, "plan");
    expect(b.allowPlan).toHaveBeenCalledWith("plan", true);
    const refused = backend({ allowPlan: async () => Promise.reject(failure("internal")) });
    expect(problem(await attach(refused, "e", ai, "plan")).fix).toBe("retry");
    expect(refused.connect).not.toHaveBeenCalled();
  });

  it("offers another AI when this one is refused, and takes the plan back", async () => {
    const b = backend({ connect: async () => Promise.reject(failure("invalid")) });
    expect(problem(await attach(b, "e", ai, "plan")).fix).toBe("other_ai");
    expect(b.allowPlan).toHaveBeenLastCalledWith("plan", false);
  });
});

describe("after an AI is connected for an employee", () => {
  const line = (patch: Partial<RunStatusLine>): RunStatusLine => ({ run_id: "r", task_id: "t", employee_id: "e", employee_name: "Ola", phase: "waiting", reason: "no_model", since: "", steps: 0, approval_id: null, tool: null, retry_at: null, detail: null, keep_going: "continue", blocked_by: null, ...patch });
  const status = (l: RunStatusLine | null, keepGoing: () => Promise<unknown> = async () => null) => ({ employee: vi.fn(async () => l), keepGoing: vi.fn(keepGoing) });

  it("carries on the work that waited for one", async () => {
    const b = status(line({}));
    expect(await carryOn(b, "e")).toBe("continued");
    expect(b.keepGoing).toHaveBeenCalledWith("r");
    expect(await carryOn(status(line({ phase: "stopped", reason: "model_error", keep_going: "start_again" })), "e")).toBe("continued");
  });

  it("says when it cannot go on yet, and calls nothing then", async () => {
    const blocked = status(line({ keep_going: null, blocked_by: "approval" }));
    expect(await carryOn(blocked, "e")).toBe("not_yet");
    expect(blocked.keepGoing).not.toHaveBeenCalled();
    expect(await carryOn(status(line({}), async () => Promise.reject(new Error("busy"))), "e")).toBe("not_yet");
  });

  it("says when nothing waited", async () => {
    for (const l of [null, line({ phase: "done", reason: "finished" }), line({ phase: "working", reason: "working" })]) {
      const b = status(l);
      expect(await carryOn(b, "e")).toBe("nothing");
      expect(b.keepGoing).not.toHaveBeenCalled();
    }
  });
});

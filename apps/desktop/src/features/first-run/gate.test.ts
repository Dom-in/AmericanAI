import { describe, expect, it } from "vitest";
import type { LocalProbe, ProviderAccount } from "@/lib/api";
import { connectionsFrom, shouldShowFirstRun } from "./gate";

describe("first-run gate", () => {
  it("shows only on first launch with no company", () => {
    expect(shouldShowFirstRun(false, 0)).toBe(true);
    expect(shouldShowFirstRun(true, 0)).toBe(false);
    expect(shouldShowFirstRun(false, 2)).toBe(false);
    expect(shouldShowFirstRun(false, undefined)).toBe(false);
  });
  it("counts keyed accounts and running local servers with models", () => {
    const accounts = [{ has_secret: true }, { has_secret: false }] as ProviderAccount[];
    const probes = [{ provider: "ollama", reachable: true, models: ["llama3"] }, { provider: "lm_studio", reachable: false, models: ["x"] }] as LocalProbe[];
    expect(connectionsFrom(accounts, probes)).toEqual({
      apiKeys: 1,
      signIn: [],
      local: [
        { runtime: "ollama", running: true, models: 1 },
        { runtime: "lm_studio", running: false, models: 0 },
      ],
    });
  });
});

import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { extAgentsApi } from "./api-ext-agents";

describe("external agent commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take", async () => {
    await extAgentsApi.list();
    expect(invoke).toHaveBeenLastCalledWith("ext_agents_list", undefined);
    await extAgentsApi.setEnabled("claude-code", false);
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_set_enabled", { id: "claude-code", enabled: false });
    await extAgentsApi.openLogin("claude-code");
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_open_login", { id: "claude-code" });
    await extAgentsApi.decide("a1", true);
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_decide", { id: "a1", approve: true });
  });
});

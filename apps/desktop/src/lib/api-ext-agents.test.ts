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

  it("send staffing and repository trust with camel-case names Tauri maps to the Rust ones", async () => {
    await extAgentsApi.repos("c1");
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_repos", { companyId: "c1" });
    await extAgentsApi.setRepoTrusted("c1", "r1", true);
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_set_repo_trusted", { companyId: "c1", repositoryId: "r1", trusted: true });
    await extAgentsApi.staffing("e1");
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_staffing", { employeeId: "e1" });
    await extAgentsApi.allowFiles("e1");
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_allow_files", { employeeId: "e1" });
    await extAgentsApi.setStaffing("e1", null);
    expect(invoke).toHaveBeenLastCalledWith("ext_agent_set_staffing", { employeeId: "e1", agentId: null });
  });
});

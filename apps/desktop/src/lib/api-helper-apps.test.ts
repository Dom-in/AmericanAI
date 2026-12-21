import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { helperAppsApi } from "./api-helper-apps";

describe("helper-app commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take, and the consent that was shown", async () => {
    await helperAppsApi.list();
    expect(invoke).toHaveBeenLastCalledWith("helper_apps_list", undefined);
    await helperAppsApi.check();
    expect(invoke).toHaveBeenLastCalledWith("helper_apps_check", undefined);
    await helperAppsApi.job("git");
    expect(invoke).toHaveBeenLastCalledWith("helper_app_job", { appId: "git" });
    await helperAppsApi.start("codex", { action: "update", scope: "user", command: "winget upgrade", consent: "abc" });
    expect(invoke).toHaveBeenLastCalledWith("helper_app_start", { appId: "codex", action: "update", consent: "abc" });
    await helperAppsApi.cancel("j1");
    expect(invoke).toHaveBeenLastCalledWith("helper_app_cancel", { jobId: "j1" });
    await helperAppsApi.openPage("claude-code", "terms");
    expect(invoke).toHaveBeenLastCalledWith("helper_app_open_page", { appId: "claude-code", page: "terms" });
  });
});

import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { prereqApi } from "./api-prereqs";

describe("missing-tool commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));

  it("send the argument names the Rust commands take", async () => {
    await prereqApi.listMissingPrereqs();
    expect(invoke).toHaveBeenLastCalledWith("prereqs_list_missing", undefined);
    await prereqApi.requestInstall("rust", { kind: "boss" }, true);
    expect(invoke).toHaveBeenLastCalledWith("prereqs_request_install", { prereqId: "rust", assignee: { kind: "boss" }, acceptLicence: true });
    await prereqApi.installStatus("r1");
    expect(invoke).toHaveBeenLastCalledWith("prereqs_install_status", { requestId: "r1" });
    await prereqApi.dismissPrereq("rust", "2026-12-19T12:00:00.000Z");
    expect(invoke).toHaveBeenLastCalledWith("prereqs_dismiss", { prereqId: "rust", until: "2026-12-19T12:00:00.000Z" });
    await prereqApi.listAssignees("rust");
    expect(invoke).toHaveBeenLastCalledWith("prereqs_list_assignees", { prereqId: "rust" });
    await prereqApi.openDownloadPage("rust");
    expect(invoke).toHaveBeenLastCalledWith("prereqs_open_download_page", { prereqId: "rust" });
  });
});

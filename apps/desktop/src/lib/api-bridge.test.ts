import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { bridgeApi } from "./api-bridge";

describe("Bridge Network commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  it("send the argument names the Rust commands take", async () => {
    const calls: [() => Promise<unknown>, string, unknown][] = [
      [bridgeApi.status, "bridge_status", undefined],
      [() => bridgeApi.accept("192.168.1.5"), "bridge_accept_computers", { ip: "192.168.1.5" }],
      [() => bridgeApi.setOn(false), "bridge_set_on", { on: false }],
      [bridgeApi.newCode, "bridge_new_code", undefined],
      [bridgeApi.cancelCode, "bridge_cancel_code", undefined],
      [() => bridgeApi.join("c"), "bridge_join", { code: "c" }],
      [() => bridgeApi.confirm("d"), "bridge_confirm", { id: "d" }],
      [() => bridgeApi.setPermission("d", "models", true), "bridge_set_permission", { id: "d", permission: "models", allowed: true }],
      [() => bridgeApi.setMainAddress("192.168.1.6:47873"), "bridge_set_main_address", { address: "192.168.1.6:47873" }],
      [() => bridgeApi.remove("d"), "bridge_remove", { id: "d" }],
      [bridgeApi.startOver, "bridge_start_over", undefined],
    ];
    for (const [run, command, args] of calls) {
      await run();
      expect(invoke).toHaveBeenLastCalledWith(command, args);
    }
  });
});

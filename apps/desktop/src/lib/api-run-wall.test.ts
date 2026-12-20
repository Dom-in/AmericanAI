import { describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import type { RunSummary } from "./api";
import { RUN_WALL_KEY, needsYou, runWallApi, toggleCompare } from "./api-run-wall";
import { queryKeys } from "./events";

describe("run wall", () => {
  it("calls the Rust command by its name", async () => {
    invoke.mockResolvedValue([]);
    await runWallApi.tiles();
    expect(invoke).toHaveBeenLastCalledWith("run_wall", undefined);
  });

  it("lives under the work key, so run events refresh it", () => {
    expect(RUN_WALL_KEY.slice(0, queryKeys.work.length)).toEqual([...queryKeys.work]);
  });

  it("compares at most two runs, dropping the oldest pick", () => {
    expect(toggleCompare([], "a")).toEqual(["a"]);
    expect(toggleCompare(["a", "b"], "c")).toEqual(["b", "c"]);
    expect(toggleCompare(["a", "b"], "a")).toEqual(["b"]);
  });

  it("needs the owner only for a held call", () => {
    const run = (status: RunSummary["status"]) => ({ status }) as RunSummary;
    expect(needsYou({ run: run("waiting_for_approval"), approval_id: null })).toBe(true);
    expect(needsYou({ run: run("working"), approval_id: "ap1" })).toBe(true);
    expect(needsYou({ run: run("working"), approval_id: null })).toBe(false);
  });
});

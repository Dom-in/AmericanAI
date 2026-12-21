import { describe, expect, it } from "vitest";
import type { RepoActionRun, RepoActionView } from "@/lib/api-repo-actions";
import { draftOf, proofChoices, runningIn, seconds, setupMissing, statusKey, statusTone } from "./logic";

const run = (over: Partial<RepoActionRun>): RepoActionRun => ({
  id: "r",
  action_id: "a",
  repository_id: "repo",
  task_id: "t",
  kind: "test",
  name: "Tests",
  command: "cargo test",
  sha256: "h",
  folder: "x",
  status: "passed",
  exit_code: 0,
  output: "",
  output_cut: false,
  error: null,
  head_commit: null,
  uncommitted: false,
  started_by: "owner",
  started_at: "2026-12-20T10:00:00Z",
  finished_at: "2026-12-20T10:00:12Z",
  proof_criterion: null,
  ...over,
});
const action = (over: Partial<RepoActionView>): RepoActionView => ({
  id: "a",
  repository_id: "repo",
  kind: "setup",
  name: "Setup",
  command: "npm ci",
  working_directory: null,
  timeout_secs: 60,
  pinned_files: [],
  sha256: "h",
  approved_by: "owner",
  approved_at: "2026-12-20T10:00:00Z",
  needs_approval: null,
  ...over,
});

describe("repository action logic", () => {
  it("offers proof only for a good check run in a task with criteria", () => {
    const folders = [{ task_id: "t", task_title: "T", branch: "b", criteria: ["tests pass"], changed_project_files: [] }];
    expect(proofChoices(run({}), folders)).toEqual(["tests pass"]);
    for (const bad of [{ status: "failed" }, { status: "running" }, { task_id: null }, { kind: "server" }, { kind: "setup" }, { task_id: "other" }] as const) {
      expect(proofChoices(run(bad), folders)).toBeNull();
    }
  });

  it("finds the run in the chosen folder only", () => {
    const runs = [run({ id: "1", status: "passed" }), run({ id: "2", status: "running", task_id: null })];
    expect(runningIn(runs, "a", null)?.id).toBe("2");
    expect(runningIn(runs, "a", "t")).toBeNull();
  });

  it("offers the setup script until its current text ran in the task's folder", () => {
    const setup = action({});
    expect(setupMissing([setup], [], "t")).toBe(setup);
    expect(setupMissing([setup], [], null)).toBeNull();
    expect(setupMissing([], [], "t")).toBeNull();
    expect(setupMissing([setup], [run({ kind: "setup" })], "t")).toBeNull();
    expect(setupMissing([setup], [run({ kind: "setup", status: "failed" })], "t")).toBe(setup);
    expect(setupMissing([setup], [run({ kind: "setup", sha256: "old" })], "t")).toBe(setup);
  });

  it("does not call an ended server a passed check", () => {
    expect(statusKey(run({}))).toBe("repoActions.status.passed");
    expect(statusKey(run({ kind: "server" }))).toBe("repoActions.status.ended");
    expect(statusTone(run({ kind: "server" }))).toBe("neutral");
  });

  it("sends only the draft fields back for a new approval", () => {
    expect(Object.keys(draftOf(action({}))).sort()).toEqual(["command", "kind", "name", "timeout_secs", "working_directory"]);
  });

  it("counts seconds", () => {
    expect(seconds(run({}))).toBe(12);
    expect(seconds(run({ finished_at: null }))).toBeNull();
  });
});

import { describe, expect, it } from "vitest";
import type { DevWorkspace, UnsavedItem } from "@/lib/api-dev-workspaces";
import { diffLines, inOrder, mayCleanUp, refreshEvery, splitUnsaved } from "./logic";

const folder = (id: string, over: Partial<DevWorkspace> = {}): DevWorkspace => ({
  id,
  repository_id: "r",
  repository: "shop",
  project: null,
  employee_id: null,
  employee_name: null,
  task_id: null,
  task_title: null,
  branch: "work/a",
  folder: "D:/w/a",
  missing: false,
  changed_files: 0,
  problem: null,
  working: false,
  working_run: null,
  running: [],
  approvals_waiting: 0,
  pull_request: null,
  can_run_actions: true,
  created_at: "2026-12-21T10:00:00Z",
  ...over,
});
const unsaved = (path: string, ignored: boolean): UnsavedItem => ({ path, sha256: "x", ignored });
const running = [{ run_id: "1", name: "Dev server", kind: "server" as const }];

describe("the list of work folders", () => {
  it("puts work going on first, then waiting requests, and keeps the order otherwise", () => {
    const list = [folder("quiet"), folder("waits", { approvals_waiting: 1 }), folder("runs", { running }), folder("old"), folder("works", { working: true })];
    expect(inOrder(list).map((w) => w.id)).toEqual(["runs", "works", "waits", "quiet", "old"]);
  });

  it("reads again by itself only while something is going on", () => {
    expect(refreshEvery(undefined)).toBe(false);
    expect(refreshEvery([folder("a", { approvals_waiting: 1 })])).toBe(false);
    expect(refreshEvery([folder("a"), folder("b", { running })])).toBeGreaterThan(0);
  });
});

describe("diffLines", () => {
  it("tells added, removed and unchanged lines apart", () => {
    expect(diffLines("@@ -1,2 +1,2 @@\n same\r\n-old\n+new\n", false)).toEqual([
      { kind: "place", text: "@@ -1,2 +1,2 @@" },
      { kind: "same", text: " same" },
      { kind: "remove", text: "-old" },
      { kind: "add", text: "+new" },
    ]);
  });

  it("shows every line of a new file as added, whatever it starts with", () => {
    expect(diffLines("- a\n\n@@ b", true)).toEqual([
      { kind: "add", text: "+- a" },
      { kind: "add", text: "+" },
      { kind: "add", text: "+@@ b" },
    ]);
    expect(diffLines("", true)).toEqual([]);
  });
});

describe("cleaning up", () => {
  const preview = (items: UnsavedItem[], blocked: string | null = null) => ({ branch: "work/a", unsaved: items, blocked });

  it("needs a yes before work that is in no commit is deleted", () => {
    const p = preview([unsaved("a.ts", false), unsaved("node_modules/", true)]);
    expect(splitUnsaved(p.unsaved).work.map((i) => i.path)).toEqual(["a.ts"]);
    expect(mayCleanUp(p, false)).toBe(false);
    expect(mayCleanUp(p, true)).toBe(true);
    expect(mayCleanUp(preview([unsaved("node_modules/", true)]), false)).toBe(true);
  });

  it("never goes ahead before the folder was read or while something is in the way", () => {
    expect(mayCleanUp(undefined, true)).toBe(false);
    expect(mayCleanUp(preview([], "something is running in this folder; stop it first"), true)).toBe(false);
  });
});

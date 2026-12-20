import { describe, expect, it } from "vitest";
import type { TaskMergeStatus, TaskPrState, TaskPullRequest } from "@/lib/api-merged-done";
import { mergeMessage, safePrUrl } from "./logic";

const pr = (state: TaskPrState, url: string | null = null): TaskPullRequest => ({ trace_id: "t", repository: "acme/widgets", number: 7, url, state, merged_at: null, last_checked_at: null, last_error: null });
const status = (over: Partial<TaskMergeStatus>): TaskMergeStatus => ({ task_id: "t", required: true, pull_requests: [pr("open")], waiting_since: null, blocking: 1, ...over });

describe("mergeMessage", () => {
  it("says what the task waits for", () => {
    expect(mergeMessage(status({}))).toBe("mergedDone.needsMerge");
    expect(mergeMessage(status({ waiting_since: "2026-12-20T10:00:00Z" }))).toBe("mergedDone.waiting");
    expect(mergeMessage(status({ pull_requests: [pr("closed")] }))).toBe("mergedDone.closedHint");
  });

  it("says so when the project does not wait", () => {
    expect(mergeMessage(status({ required: false, blocking: 0 }))).toBe("mergedDone.notRequired");
  });

  it("is silent without a pull request or once it is merged", () => {
    expect(mergeMessage(status({ pull_requests: [], blocking: 0 }))).toBeNull();
    expect(mergeMessage(status({ pull_requests: [pr("merged")], blocking: 0 }))).toBeNull();
  });
});

describe("safePrUrl", () => {
  it("links only to https addresses", () => {
    expect(safePrUrl(pr("open", "https://github.com/acme/widgets/pull/7"))).toBe("https://github.com/acme/widgets/pull/7");
    expect(safePrUrl(pr("open", "javascript:alert(1)"))).toBeNull();
    expect(safePrUrl(pr("open"))).toBeNull();
  });
});

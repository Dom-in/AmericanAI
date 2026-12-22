/**
 * Review inbox: reason texts, batched comments, the command arguments, and static
 * rendering of the rank and file list (vitest runs in node without a DOM library).
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { reviewInboxApi, type InboxItem, type RiskReason } from "@/lib/api-review-inbox";
import { InboxFiles, InboxRisk } from "./InboxEntry";
import { composeFeedback, reasonText } from "./inbox-logic";

const textOf = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").replace(/&quot;/g, '"').replace(/&#x27;/g, "'");

function item(extra: Partial<InboxItem> = {}): InboxItem {
  return {
    key: "task:t1",
    kind: "work_review",
    title: "Write the guide",
    since: "2026-12-19T10:00:00Z",
    approval: null,
    review: null,
    diff: {
      files: [
        { run_id: "r1", path: ".github/workflows/ci.yml", kind: "modified", lines_changed: 12, sensitive: "ci", diff: null },
        { run_id: "r1", path: "logo.png", kind: "created", lines_changed: null, sensitive: null, diff: null },
      ],
      lines_changed: 12,
      unmeasured_files: 1,
      files_unknown: false,
      files_by_size: 0,
    },
    report: { run_id: "r1", checks_passed: 1, checks_failed: 1, checks_unknown: 0, tests_recorded: true, files_recorded: 2, contradicted_claims: ["all tests pass"], unsupported_claims: 0, unconfirmed_calls: 0 },
    risk: {
      score: 55,
      level: "high",
      reasons: [
        { factor: "sensitive_paths", kind: "ci", paths: [".github/workflows/ci.yml"], points: 20 },
        { factor: "checks_failed", points: 20 },
        { factor: "contradicted_claims", count: 1, points: 15 },
        { factor: "size_unknown", files: 1, points: 0 },
      ],
    },
    fingerprint: "f1",
    seen: "changed_since_seen",
    seen_at: "2026-12-19T09:00:00Z",
    problems: [],
    ...extra,
  };
}

describe("reason texts", () => {
  it("say what each factor found and the points it added", () => {
    const cases: [RiskReason, string][] = [
      [{ factor: "risk_class", level: "critical", points: 40 }, "The action is critical risk (+40)"],
      [{ factor: "action_deletes", points: 20 }, "The action deletes something (+20)"],
      [{ factor: "deletes", count: 3, points: 19 }, "Files deleted: 3 (+19)"],
      [{ factor: "sensitive_paths", kind: "secret", paths: [".env", "id_rsa"], points: 30 }, "Touches what looks like a secret: .env and id_rsa (+30)"],
      [{ factor: "lines_changed", lines: 1200, points: 15 }, "Lines changed: 1,200 (+15)"],
      [{ factor: "no_tests", points: 10 }, "Files changed and no test was recorded (+10)"],
      [{ factor: "size_unknown", files: 2, points: 0 }, "Files whose size could not be measured: 2"],
      [{ factor: "outside_agent", count: 4, points: 15 }, "Files an AI app changed: 4 (+15)"],
      [{ factor: "files_unknown", points: 15 }, "An AI app worked and its files could not be read (+15)"],
    ];
    for (const [reason, text] of cases) expect(reasonText(reason)).toBe(text);
  });
});

describe("batched comments", () => {
  it("are sent back as one follow-up after the owner's own words", () => {
    const text = composeFeedback("  Please tidy up. ", [
      { path: "src/a.rs", text: " rename this " },
      { path: null, text: "add a test" },
      { path: "src/b.rs", text: "   " },
    ]);
    expect(text).toBe("Please tidy up.\n\nReview comments (2):\n- src/a.rs: rename this\n- add a test");
  });

  it("work without the owner's own words, and leave plain feedback alone", () => {
    expect(composeFeedback("", [{ path: null, text: "add a test" }])).toBe("Review comments (1):\n- add a test");
    expect(composeFeedback(" Redo it ", [])).toBe("Redo it");
  });
});

describe("inbox commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue(null));

  it("send the argument names the Rust commands take, fingerprint included", async () => {
    await reviewInboxApi.list(null);
    expect(invoke).toHaveBeenLastCalledWith("review_inbox", { companyId: null });
    await reviewInboxApi.markSeen("task:t1", "f1");
    expect(invoke).toHaveBeenLastCalledWith("review_inbox_mark_seen", { key: "task:t1", fingerprint: "f1" });
    await reviewInboxApi.approve("a1", "f1", null);
    expect(invoke).toHaveBeenLastCalledWith("review_inbox_approve", { id: "a1", fingerprint: "f1", note: null });
    await reviewInboxApi.complete("t1", "f1", [{ index: 0 }]);
    expect(invoke).toHaveBeenLastCalledWith("review_inbox_complete", { taskId: "t1", fingerprint: "f1", verified: [{ index: 0 }] });
  });
});

describe("rendering", () => {
  const inRouter = (el: ReturnType<typeof createElement>) => textOf(renderToStaticMarkup(createElement(MemoryRouter, null, el)));
  const risk = (props: Parameters<typeof InboxRisk>[0]) => inRouter(createElement(InboxRisk, props));
  const files = (props: Parameters<typeof InboxFiles>[0]) => inRouter(createElement(InboxFiles, props));

  it("shows the rank, every reason, the run report and that it changed since it was seen", () => {
    const text = risk({ item: item(), onMarkSeen: () => {} });
    expect(text).toContain("Risk score 55");
    expect(text).toContain("Changed since you looked");
    expect(text).toContain("Touches CI or release pipelines: .github/workflows/ci.yml (+20)");
    expect(text).toContain("A recorded check failed (+20)");
    expect(text).toContain("Checks: 1 passed, 1 failed, 0 unknown.");
    expect(text).toContain('The employee said "all tests pass", but the record shows otherwise');
    expect(text).toContain("Mark as seen");
    expect(text).toContain("not by a model");
  });

  it("offers no mark-as-seen for an item already seen as it is", () => {
    const text = risk({ item: item({ seen: "seen", risk: { score: 0, level: "low", reasons: [] } }), onMarkSeen: () => {} });
    expect(text).not.toContain("Mark as seen");
    expect(text).toContain("Nothing on record makes this risky.");
  });

  it("lists changed files with size and sensitive kind, and offers comments only on handed-in work", () => {
    const work = files({ item: item(), comments: [{ path: "logo.png", text: "too big" }], onComments: () => {} });
    expect(work).toContain("Changed files (12 lines)");
    expect(work).toContain(".github/workflows/ci.yml");
    expect(work).toContain("12 lines");
    expect(work).toContain("size not measured");
    expect(work).toContain("CI");
    expect(work).toContain("logo.png: too big");
    expect(work).toContain("Comments to send back: 1");
    const approval = files({ item: item({ kind: "tool_approval" }), comments: null, onComments: () => {} });
    expect(approval).not.toContain("Comment on the work");
  });

  it("never says that nothing changed, or that the risk is low, when an AI app's files could not be read", () => {
    const unknown = item({
      diff: { files: [], lines_changed: null, unmeasured_files: 0, files_unknown: true, files_by_size: 0 },
      report: null,
      risk: { score: 15, level: "medium", reasons: [{ factor: "files_unknown", points: 15 }] },
    });
    const list = files({ item: unknown, comments: null, onComments: () => {} });
    expect(list).toContain("could not be read, so this list may be incomplete");
    expect(list).not.toContain("No file changes were recorded.");
    const rank = risk({ item: unknown });
    expect(rank).toContain("Risk unknown");
    expect(rank).not.toContain("Medium risk");
    const high = risk({ item: item({ diff: { ...unknown.diff }, risk: { score: 40, level: "high", reasons: [] } }) });
    expect(high).toContain("High risk");
    expect(high).not.toContain("Risk unknown");
  });

  it("says when large files are compared only by size and time", () => {
    const base = item();
    expect(files({ item: base, comments: null, onComments: () => {} })).not.toContain("size and time");
    const big = files({ item: item({ diff: { ...base.diff, files_by_size: 2 } }), comments: null, onComments: () => {} });
    expect(big).toContain("Files too large to compare by content: 2. A later change that keeps their size and time would not be noticed.");
  });
});

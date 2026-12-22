import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { BestFor, LearnedItem } from "@/lib/api-learned";
import { queryKeys } from "@/lib/events";
import { LearnedCard } from "./LearnedCard";
import { LearnedNote } from "./LearnedNote";
import { Compared, Repeated } from "./LearnedPage";

const lesson: LearnedItem = {
  id: "l1",
  company_id: "c1",
  employee_id: "e1",
  employee_name: "Ada",
  kind: "lesson",
  rule: "sent_back",
  tool: null,
  state: "trying",
  decided_by_owner: false,
  text: "Add a summary <b>first</b>",
  edited: false,
  task_id: "t1",
  task_title: "Weekly report",
  created_at: "2026-12-21T10:00:00Z",
  times: 1,
  given_to: 1,
  measure: { before: { with_problem: 1, tasks: 1 }, after: { with_problem: 0, tasks: 1 }, needed: 3, verdict: "not_enough_data" },
  shared_from: null,
  share_with: [],
  can_undo: null,
  history: [{ at: "2026-12-21T10:00:00Z", by_owner: false, action: "learned", measure: null }],
};

function html(node: React.ReactNode, items: LearnedItem[] = []): string {
  const client = new QueryClient();
  client.setQueryData(queryKeys.taskLearned("t1"), items);
  return renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <MemoryRouter>{node}</MemoryRouter>
    </QueryClientProvider>,
  );
}
const card = (over: Partial<LearnedItem>) => html(<ul><LearnedCard item={{ ...lesson, ...over }} /></ul>);

describe("LearnedCard", () => {
  it("shows what was learned, from which task and how sure it is, with the owner's choices", () => {
    const out = card({});
    expect(out).toContain("Add a summary &lt;b&gt;first&lt;/b&gt;");
    expect(out).toContain('href="/tasks/t1"');
    expect(out).toContain("Not enough data yet: 1 of 3 similar tasks");
    for (const word of [">Keep<", ">Change<", ">Forget<"]) expect(out).toContain(word);
    expect(out).not.toContain("Undo");
  });

  it("offers to use a lesson again that was put away, and nothing else", () => {
    const out = card({ state: "retired", can_undo: "did_not_help" });
    expect(out).toContain("Use again");
    expect(out).not.toContain(">Keep<");
    expect(out).not.toContain(">Change<");
  });

  it("offers to pass a lesson on only when a colleague could use it", () => {
    expect(card({ state: "kept" })).not.toContain("Pass on");
    const bob = { employee_id: "e2", name: "Bob", title: "Writer", same_role: true, same_project: false };
    expect(card({ state: "kept", share_with: [bob] })).toContain("Pass on");
    expect(card({ shared_from: "Cleo" })).toContain("passed on from Cleo");
  });

  it("shows advice as something for the owner to do, never as something the app changed", () => {
    const out = card({ kind: "advice", rule: "request_rejected", text: "" });
    expect(out).toContain("You can choose one on the employee’s page");
    expect(out).toContain("I did this");
    expect(out).not.toContain(">Change<");
  });
});

describe("Repeated work", () => {
  it("leads to the drafted skill and approves nothing itself", () => {
    const out = html(<Repeated work={{ task_id: "t1", task_title: "Weekly report 3", times: 3, proposal_id: "p1", skill_name: "weekly-report" }} />);
    expect(out).toContain("the same work 3 times");
    expect(out).toContain('href="/skills"');
    expect(out).not.toContain("<button");
  });
});

describe("Who does what best", () => {
  const best: BestFor = { work_kind: "bug", compared: "employees", options: [{ id: "e1", name: "Ada", tally: { with_problem: 1, tasks: 10 }, usual: { seconds: 240, tokens: 12_000, cost_usd: 0.03 } }, { id: "e2", name: "Bob", tally: { with_problem: 5, tasks: 10 }, usual: { seconds: null, tokens: null, cost_usd: null } }], verdict: "first", needed: 10 };
  it("names someone only when the counts say so, and shows the counts", () => {
    const out = html(<Compared best={best} />);
    expect(out).toContain("Ada had clearly fewer problems");
    expect(out).toContain("9 of 10 tasks without problems");
    expect(out).toContain("5 of 10 tasks without problems");
    expect(out).toContain("A usual task: 4m · 12K tokens · $0.03");
    expect(out).toContain("A usual task: time not known · tokens not known · cost not known");
    const early = html(<Compared best={{ ...best, verdict: "not_enough_data" }} />);
    expect(early).toContain("Not enough data yet");
    expect(early).not.toContain("fewer problems");
  });
});

describe("LearnedNote", () => {
  it("is quiet until something was learned from the task", () => {
    expect(html(<LearnedNote taskId="t1" />)).toBe("");
    expect(html(<LearnedNote taskId="t1" />, [{ ...lesson, state: "forgotten" }])).toBe("");
    const out = html(<LearnedNote taskId="t1" />, [lesson]);
    expect(out).toContain("Ada learned from this");
    expect(out).toContain('href="/learned"');
  });
});

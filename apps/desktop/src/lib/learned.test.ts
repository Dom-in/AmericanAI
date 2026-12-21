import { afterEach, beforeAll, describe, expect, it } from "vitest";
import type { LearnedItem, Measure } from "./api-learned";
import { loadLocale, setLocale } from "./i18n";
import { groupLearned, lessonText, numbersText, verdictText } from "./learned";

const measure = (over: Partial<Measure>): Measure => ({ before: { with_problem: 1, tasks: 1 }, after: { with_problem: 0, tasks: 0 }, needed: 3, verdict: "not_enough_data", ...over });

const item = (over: Partial<LearnedItem>): LearnedItem => ({
  id: "i",
  company_id: "c",
  employee_id: "e",
  employee_name: "Ada",
  kind: "lesson",
  rule: "loop_breaker",
  tool: null,
  state: "trying",
  decided_by_owner: false,
  text: "stored words",
  edited: false,
  task_id: "t",
  task_title: "Sort the files",
  created_at: "2026-12-21T10:00:00Z",
  times: 1,
  given_to: 0,
  measure: null,
  shared_from: null,
  share_with: [],
  can_undo: null,
  history: [],
  ...over,
});

describe("what was learned", () => {
  beforeAll(() => loadLocale("pl"));
  afterEach(() => setLocale("en"));

  it("says nothing about help until there is enough later work", () => {
    expect(verdictText(measure({ after: { with_problem: 0, tasks: 2 } }))).toContain("2 of 3");
    expect(verdictText(measure({ after: { with_problem: 2, tasks: 4 } }))).not.toMatch(/\d/);
    expect(numbersText(measure({}))).toBeNull();
    expect(numbersText(measure({ before: { with_problem: 2, tasks: 3 }, after: { with_problem: 1, tasks: 4 } }))).toMatch(/2 of 3.*1 of 4/);
  });

  it("shows the app's own lessons in the owner's language, and the owner's words as they are", async () => {
    expect(lessonText(item({}))).not.toBe("stored words");
    const english = lessonText(item({ rule: "tool_failing", tool: "fs.read" }));
    expect(english).toContain("fs.read");
    await setLocale("pl");
    expect(lessonText(item({ rule: "tool_failing", tool: "fs.read" }))).not.toBe(english);
    expect(lessonText(item({ edited: true }))).toBe("stored words");
    expect(lessonText(item({ rule: "sent_back" }))).toBe("stored words");
  });

  it("puts what only the owner can do first, and what is out of use last", () => {
    const g = groupLearned([item({ id: "a" }), item({ id: "b", kind: "advice" }), item({ id: "c", kind: "advice", state: "kept" }), item({ id: "d", state: "retired" }), item({ id: "e", state: "forgotten" })]);
    expect([g.todo, g.inUse, g.out].map((l) => l.map((i) => i.id))).toEqual([["b"], ["a", "c"], ["d", "e"]]);
  });
});

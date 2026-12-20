import { describe, expect, it } from "vitest";
import { t } from "@/lib/i18n";
import { emptyGitHubForm, GITHUB_ACTIONS, GITHUB_EVENTS, GITHUB_OUTCOMES, githubProblems, peopleOf, toGitHubSpec, type GitHubForm } from "./model";

const form = (over: Partial<GitHubForm>): GitHubForm => ({ ...emptyGitHubForm(), name: "Triage", company: "c1", repository: "r1", people: "alice", instructions: "Look at it", ...over });

describe("automations started by GitHub", () => {
  it("builds the spec the backend takes", () => {
    expect(toGitHubSpec(form({ people: "@alice, Bob\nALICE", label: "left over" }))).toEqual({
      name: "Triage",
      company: "c1",
      repository_id: "r1",
      event: "issue_opened",
      label: null,
      people: ["alice", "Bob"],
      action: { type: "create_task", instructions: "Look at it", assignee_id: null },
      max_runs_per_hour: 6,
    });
    const other = toGitHubSpec(form({ event: "label_added", label: " ai ", action: "start_automation", target: "w1", company: "" }));
    expect([other.label, other.company, other.action]).toEqual(["ai", null, { type: "start_automation", workflow_id: "w1" }]);
    expect(toGitHubSpec(form({ action: "notify" })).action).toEqual({ type: "notify" });
  });

  it("never lets a form through without people", () => {
    expect(githubProblems(form({ people: " , " }))).toEqual(["needPeople"]);
    expect(githubProblems(form({ people: "a/b" }))).toEqual(["needPeople"]);
    expect(githubProblems(form({ people: Array.from({ length: 21 }, (_, i) => `u${i}`).join(" ") }))).toEqual(["needPeople"]);
    expect(peopleOf("dependabot[bot]")).toEqual(["dependabot[bot]"]);
    expect(githubProblems(form({ people: "dependabot[bot]" }))).toEqual([]);
  });

  it("says what is missing", () => {
    expect(githubProblems(form({}))).toEqual([]);
    expect(githubProblems(emptyGitHubForm())).toEqual(["needRepository", "needPeople", "needCompany", "needInstructions", "needName"]);
    expect(githubProblems(form({ event: "label_added" }))).toEqual(["needLabel"]);
    expect(githubProblems(form({ action: "start_automation" }))).toEqual(["needTarget"]);
    expect(githubProblems(form({ action: "notify", company: "" }))).toEqual([]);
    expect(githubProblems(form({ perHour: 61 }))).toEqual(["needPerHour"]);
  });

  it("has a text for every choice, outcome and problem", () => {
    const keys = [
      ...GITHUB_EVENTS.map((e) => `event.${e}`),
      ...GITHUB_ACTIONS.map((a) => `action.${a}`),
      ...GITHUB_OUTCOMES.map((o) => `outcome.${o}`),
      ...["needRepository", "needLabel", "needPeople", "needCompany", "needInstructions", "needTarget", "needName", "needPerHour"],
    ];
    for (const k of keys) expect(t(`githubTriggers.${k}`), k).not.toBe(`githubTriggers.${k}`);
  });
});

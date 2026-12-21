/** Rendering tests: static markup in node, with what the backend answered already in the cache. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { GrantOptions } from "@/lib/api-grants";
import type { UnaskedView } from "@/lib/api-unasked";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { EmployeeRules } from "./EmployeeRules";
import { ToolUse } from "./ChangeAbilitiesDialog";
import { GrantChoices } from "./GrantChoices";
import { RulesLinks } from "./RulesLink";

const view = (over: Partial<UnaskedView> = {}): UnaskedView => ({
  employee: "e1",
  name: "Ada",
  company: "c1",
  standing: "employed",
  policy: "ask_for_high_risk",
  company_policy: "ask_for_high_risk",
  stopped: false,
  outside_agent: null,
  plan_first: null,
  uses_tools: true,
  first_ai: null,
  without_effect: [],
  groups: [
    {
      group: "files_change",
      answer: "depends",
      lines: [
        { key: "write_files", tool_name: null, app: null, answer: "alone", reason: "routine" },
        { key: "delete_folder", tool_name: null, app: null, answer: "asks", reason: "destructive" },
      ],
      abilities: [{ ability: "change_files", on: true, company_allows: true }],
    },
    { group: "git", answer: "never", lines: [{ key: "git_push", tool_name: null, app: null, answer: "never", reason: "company_off" }], abilities: [{ ability: "use_git", on: false, company_allows: false }] },
  ],
  reads_in_automations: true,
  for_everyone: [{ key: "secret_files", tool_name: null, app: null, answer: "never", reason: "nobody" }],
  ...over,
});

function page(v: UnaskedView | null): string {
  const client = new QueryClient();
  client.setQueryData(queryKeys.orgView("c1", false), { employees: v ? [{ employee: { id: v.employee, name: v.name } }] : [] });
  if (v) client.setQueryData([...GRANTS_KEY, "unasked", v.employee], v);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, createElement(EmployeeRules, { companyId: "c1" }))));
}

describe("the rules of one employee", () => {
  it("says what is done alone, asked for and never done, with the reason and a named button", () => {
    const html = page(view());
    expect(html).toContain("<strong>Does it alone: </strong>write, edit and move files");
    expect(html).toContain("<strong>Asks first: </strong>delete a folder with everything in it");
    expect(html).toContain("This can wipe work, so you are asked every time");
    expect(html).toContain('aria-label="Change: Change files"');
    expect(html).toContain("open files with passwords and keys");
    expect(html).toContain("Spend money");
  });

  it("puts an outside program first and folds the list that does not bind it", () => {
    const html = page(view({ outside_agent: { id: "claude-code", name: "Claude Code" } }));
    expect(html).toContain("Ada works through Claude Code");
    expect(html).toContain("We cannot control or list each of those steps");
    expect(html).not.toContain("write, edit and move files");
  });

  it("says when everything is stopped or the employee is away", () => {
    const html = page(view({ stopped: true, standing: "suspended" }));
    expect(html).toContain("Everything is stopped now");
    expect(html).toContain("On leave");
  });

  it("says for each employee what is left in work an automation started", () => {
    const reads = "opens and searches ordinary files there alone";
    expect(page(view())).toContain(reads);
    const html = page(view({ reads_in_automations: false }));
    expect(html).not.toContain(reads);
    expect(html).toContain("Whatever this employee does there is refused");
  });

  it("offers one employee only rules stricter than the company's", () => {
    const own = (over: Partial<UnaskedView>) => page(view(over)).split("When Ada asks you</h3>")[1]!.split("</select>")[0]!;
    expect(own({})).toContain("Every action that changes something asks you first");
    expect(own({})).toMatch(/<option value="allow_within_limits" selected="">/);
    expect(own({})).not.toContain("Only critical or destructive");
    const set = own({ policy: "always_ask" });
    expect(set).toMatch(/<option value="always_ask" selected=""/);
  });

  it("offers to hire when nobody works here", () => {
    expect(page(null)).toContain('href="/employees"');
  });
});

describe("giving the first thing", () => {
  const said = (over: Partial<UnaskedView>) => renderToStaticMarkup(createElement(ToolUse, { view: view(over) }));

  it("says once what comes with it and that the AI must be able to use tools", () => {
    expect(said({ uses_tools: false })).toContain("needs an AI that can use tools");
    expect(said({ uses_tools: true })).toBe("");
    expect(said({ uses_tools: false, outside_agent: { id: "claude-code", name: "Claude Code" } })).toBe("");
  });

  it("names the AI when it cannot, or when nobody knows", () => {
    expect(said({ first_ai: { name: "Tiny 1B", tools: "no" } })).toContain("Ada uses Tiny 1B now, and it cannot use tools");
    expect(said({ first_ai: { name: "Tiny 1B", tools: "unknown" } })).toContain("nobody has checked yet");
    expect(said({ first_ai: { name: "Tiny 1B", tools: "yes" } })).toBe("");
  });

  it("is reached from a channel, for each person it is about", () => {
    const links = (people: { id: string; name: string }[]) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(RulesLinks, { companyId: "c1", people })));
    const html = links([{ id: "e1", name: "Ada" }, { id: "e2", name: "Ben" }]);
    expect(html).toContain('href="/permissions?employee=e1&amp;change=messages"');
    expect(html).toContain("Choose what Ben may do");
    expect(links([])).toBe("");
  });
});

describe("the choices on an approval card", () => {
  const card = (over: Partial<GrantOptions>) => {
    const client = new QueryClient();
    const options: GrantOptions = { grant_note: null, action: "write", can_allow_for_run: true, can_allow_for_day: true, can_always_allow: true, not_offered: null, suggestion: null, ...over };
    client.setQueryData([...GRANTS_KEY, "options", "a1"], options);
    return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(GrantChoices, { approvalId: "a1" })));
  };

  it("offers 24 hours with the end time beside it", () => {
    const html = card({});
    expect(html).toContain("Allow for 24 hours");
    expect(html).toMatch(/without asking, until .*\d/);
    expect(html.indexOf("Allow for this run")).toBeLessThan(html.indexOf("Allow for 24 hours"));
  });

  it("does not offer it where the backend would refuse", () => {
    expect(card({ can_allow_for_day: false, can_always_allow: false })).not.toContain("24 hours");
  });
});

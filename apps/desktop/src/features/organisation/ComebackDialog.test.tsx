import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { Employee } from "@/lib/api";
import type { EmployeeComeback } from "@/lib/api-comeback";
import { ComebackForm } from "./ComebackDialog";

const ada = { id: "e1", company_id: "c1", name: "Ada", title: "Developer", role_kind: "specialist", status: "retired" } as Employee;
const nothing: EmployeeComeback = { obstacle: null, manager_id: null, manager_gone: false, department_id: null, department_full: null, tools: [], extra_authority: false, timer_on: false, standing_approvals: 0, open_tasks: 0, automations: [] };

function html(found: Partial<EmployeeComeback>, employee: Partial<Employee> = {}): string {
  return renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <ComebackForm employee={{ ...ada, ...employee }} org={undefined} found={{ ...nothing, ...found }} onClose={() => {}} />
    </QueryClientProvider>,
  );
}

const confirm = (out: string) => /<button[^>]*type="submit"[^>]*>/.exec(out)?.[0] ?? "";

describe("ComebackForm", () => {
  it("asks what they may use, with nothing chosen, before it can be confirmed", () => {
    const out = html({ tools: ["fs.read"] });
    expect(out).toContain("Read workspace files");
    expect(out).not.toContain("checked");
    expect(confirm(out)).toContain("disabled");
  });

  it("asks nothing when they had no tools", () => {
    const out = html({});
    expect(out).not.toContain('type="radio"');
    expect(confirm(out)).not.toContain("disabled");
  });

  it("says what waits for them and that nothing starts by itself", () => {
    const out = html({ open_tasks: 2, automations: ["Write the news"], timer_on: true, standing_approvals: 1 });
    expect(out).toContain("They come back paused");
    expect(out).toContain("2 unfinished tasks");
    expect(out).toContain("Write the news");
    expect(out).toContain("timer is switched off");
    expect(out).toContain("1 “always allow” answer ends");
  });

  it("explains why someone cannot come back, without a confirm button", () => {
    for (const [obstacle, text] of [
      [{ kind: "company_full", max: 3 }, "maximum of 3 employees"],
      [{ kind: "has_ceo", name: "Bob" }, "Bob is the CEO now"],
    ] as const) {
      const out = html({ obstacle });
      expect(out).toContain(text);
      expect(confirm(out)).toBe("");
    }
  });

  it("says when the old manager or department is not available", () => {
    const out = html({ manager_gone: true, department_full: "Sales" });
    expect(out).toContain("old manager can no longer manage them");
    expect(out).toContain("“Sales” is full");
    expect(html({}, { role_kind: "ceo" })).not.toContain("Reports to");
  });
});

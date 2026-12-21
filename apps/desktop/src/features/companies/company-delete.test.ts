import { QueryClient } from "@tanstack/react-query";
import { describe, expect, it } from "vitest";
import type { CompanyContents } from "@/lib/api-company-delete";
import { describeRefs, mergeNames } from "@/lib/activity";
import { pickCompany } from "@/lib/company";
import { invalidateAllPrefixes, invalidationsFor, queryKeys } from "@/lib/events";
import { drafts, openTabs } from "../chat/stored";
import { contentLines, forgetCompany, nameMatches } from "./company-delete";

const none: CompanyContents = { employees: 0, tasks: 0, open_tasks: 0, projects: 0, goals: 0, chats: 0, automations: 0, knowledge: 0, documents: 0, analysis_copies: 0, waiting: 0 };

describe("deleting a company", () => {
  it("lists what goes with its count and leaves out what there is none of", () => {
    expect(contentLines(none)).toEqual([]);
    expect(contentLines({ ...none, employees: 2, tasks: 5, open_tasks: 1, chats: 1 })).toEqual(["2 employees", "5 tasks (1 unfinished)", "1 chat"]);
    expect(contentLines({ ...none, tasks: 1, documents: 3 })).toEqual(["1 task", "3 documents"]);
  });

  it("wants the whole name, and nothing typed is never the name", () => {
    expect(nameMatches(" Studio ", "Studio")).toBe(true);
    expect(nameMatches("studio", "Studio")).toBe(false);
    expect(nameMatches("", "")).toBe(false);
  });

  it("closes its people's chats, drops their drafts and takes it off the list", () => {
    openTabs.set(["ada", "bob"]);
    drafts.set({ ada: "half a sentence", bob: "keep" });
    const client = new QueryClient();
    client.setQueryData(queryKeys.companyList, [{ id: "a" }, { id: "b" }]);
    forgetCompany(client, "a", ["ada"]);
    expect(openTabs.get()).toEqual(["bob"]);
    expect(drafts.get()).toEqual({ bob: "keep" });
    const left = client.getQueryData<{ id: string }[]>(queryKeys.companyList)!;
    expect(left).toEqual([{ id: "b" }]);
    // The last chosen company was the deleted one: the next is shown, or none at all.
    expect(pickCompany(left as never, "a")).toEqual({ id: "b" });
    expect(pickCompany([], "a")).toBeNull();
  });

  it("makes every screen read again when a company is deleted anywhere", () => {
    expect(invalidationsFor({ kind: "company_deleted" })).toEqual(invalidateAllPrefixes().filter((p) => p !== queryKeys.conversations));
  });

  it("names a deleted company as deleted in the activity", () => {
    const names = mergeNames([{ names: { companies: {}, deleted_companies: { a: "Studio" }, employees: { ada: { name: "Ada", title: "", company_id: "a" } }, tasks: {} } }]);
    expect(describeRefs({ companyId: "a", employeeId: "ada", taskId: null }, names, { company: true, employee: true, task: true })).toEqual(["Ada", "Studio (deleted)"]);
  });
});

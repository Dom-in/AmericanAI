import { describe, expect, it } from "vitest";
import { NO_FILE_FILTERS, fileQuery, filtersFromParams, folderOf, isFiltered, paramsFromFilters, workLink, type FileFilters } from "./file-library";

describe("file library filters", () => {
  it("survive a trip through the address", () => {
    const f: FileFilters = { search: "q3 report", type: "data", employee: "e1", task: "t1" };
    expect(filtersFromParams(new URLSearchParams(paramsFromFilters(f).toString()))).toEqual(f);
    expect(paramsFromFilters(NO_FILE_FILTERS).toString()).toBe("");
    expect(filtersFromParams(new URLSearchParams())).toEqual(NO_FILE_FILTERS);
  });

  it("ignore an unknown type in the address", () => {
    expect(filtersFromParams(new URLSearchParams("type=movie")).type).toBe("");
  });

  it("say whether anything is filtered", () => {
    expect(isFiltered(NO_FILE_FILTERS)).toBe(false);
    expect(isFiltered({ ...NO_FILE_FILTERS, search: "  " })).toBe(false);
    expect(isFiltered({ ...NO_FILE_FILTERS, task: "t1" })).toBe(true);
  });

  it("become a query with null for what is not set", () => {
    expect(fileQuery("c1", { ...NO_FILE_FILTERS, search: " plan " }, 7)).toEqual({ company: "c1", search: "plan", file_type: null, employee: null, task: null, before: 7 });
  });
});

describe("workLink", () => {
  it("opens the task, or the run when there is no task to open", () => {
    expect(workLink({ task_id: "t1", task_title: "Write", run_id: "r1" })).toEqual({ to: "/tasks/t1", isTask: true });
    expect(workLink({ task_id: "t1", task_title: null, run_id: "r1" })).toEqual({ to: "/agents/r1", isTask: false });
    expect(workLink({ task_id: null, task_title: null, run_id: "r1" })).toEqual({ to: "/agents/r1", isTask: false });
  });
});

describe("folderOf", () => {
  it("is the path without the file name", () => {
    expect(folderOf("a/b/c.md")).toBe("a/b");
    expect(folderOf("c.md")).toBe("");
  });
});

import { describe, expect, it } from "vitest";
import { searchCompany, searchHint, searchHref, searchable } from "./search";

describe("global search", () => {
  it("opens the right screen", () => {
    expect(searchHref({ screen: "task", id: "t" })).toBe("/tasks/t");
    expect(searchHref({ screen: "employee", id: "e" })).toBe("/employees/e");
    expect(searchHref({ screen: "project", id: "p" })).toBe("/projects/p");
    expect(searchHref({ screen: "conversation", id: "c" })).toBe("/workspace/c");
    expect(searchHref({ screen: "company", id: "c" })).toBe("/companies");
    expect(searchHref({ screen: "departments", company_id: "c" })).toBe("/departments");
    expect(searchHref({ screen: "channel", id: "c" })).toBe("/communication/c");
    expect(searchHref({ screen: "none" })).toBeNull();
  });
  it("switches to the result's company first", () => {
    expect(searchCompany({ company_id: null, target: { screen: "departments", company_id: "c1" } })).toBe("c1");
    expect(searchCompany({ company_id: null, target: { screen: "company", id: "c2" } })).toBe("c2");
    expect(searchCompany({ company_id: "c3", target: { screen: "task", id: "t" } })).toBe("c3");
  });
  it("builds hints and ignores one-letter queries", () => {
    expect(searchHint({ detail: "Writer", company_name: "Studio" }, true)).toBe("Writer · Studio");
    expect(searchHint({ detail: "Writer", company_name: "Studio" }, false)).toBe("Writer");
    expect(searchHint({ detail: null, company_name: null }, true)).toBeUndefined();
    expect(searchHint({ kind: "task", detail: "in progress, Ada", company_name: null }, true)).toBe("In progress, Ada");
    expect(searchHint({ kind: "project", detail: "active", company_name: "Studio" }, true)).toBe("Active · Studio");
    expect(searchHint({ kind: "message", detail: "completed", company_name: null }, true)).toBe("completed");
    expect(searchable(" a ")).toBe(false);
    expect(searchable("ad")).toBe(true);
  });
});

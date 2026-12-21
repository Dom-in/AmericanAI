/** Adding an agent: a company that already has it can still hire from here. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { queryKeys } from "@/lib/events";
import { AddToCompanyDialog } from "./AddToCompanyDialog";

function dialog(addedTo: string[]): string {
  const client = new QueryClient({ defaultOptions: { queries: { enabled: false } } });
  client.setQueryData(queryKeys.companyList, [
    { id: "c1", name: "Shop" },
    { id: "c2", name: "Studio" },
  ]);
  const target = { key: "builtin:writer", name: "Writer", addedTo, withheld: [] };
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(AddToCompanyDialog, { target, onClose: () => undefined })));
}

describe("AddToCompanyDialog", () => {
  it("offers to hire in each company that has the agent, and to add it to the others", () => {
    const html = dialog(["c1"]);
    expect(html).toContain('aria-label="Hire Writer in Shop"');
    expect(html).not.toContain('aria-label="Hire Writer in Studio"');
    expect(html).toContain("Add and hire");
  });

  it("has no adding buttons that can never work when every company has it", () => {
    const html = dialog(["c1", "c2"]);
    expect(html).toContain('aria-label="Hire Writer in Shop"');
    expect(html).toContain('aria-label="Hire Writer in Studio"');
    expect(html).not.toContain("Add and hire");
    expect(html).not.toContain("Only add");
  });

  it("only adds when no company has it yet", () => {
    const html = dialog([]);
    expect(html).toContain("Add and hire");
    expect(html).not.toContain("Hire Writer in");
  });
});

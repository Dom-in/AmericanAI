import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import { AGENT_APPS, type ExtensionGrant } from "@/lib/api-extensions";
import type { Held } from "@/lib/api-unasked";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { ExtensionGrantsPanel } from "./ExtensionGrantsPanel";

function html(grant: Partial<ExtensionGrant>, employeeId?: string, held: Held[] | null = []): string {
  const row: ExtensionGrant = { tool: AGENT_APPS, kind: "agent_apps", label: "from the backend", known: true, company_allows: false, employee_has: employeeId ? false : null, ...grant };
  const client = new QueryClient();
  client.setQueryData(queryKeys.extensionGrants("c1", employeeId ?? null), [row]);
  if (employeeId && held) client.setQueryData([...GRANTS_KEY, "unasked", employeeId], { without_effect: held });
  return renderToStaticMarkup(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <ExtensionGrantsPanel companyId="c1" employeeId={employeeId} name="Ada" />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("ExtensionGrantsPanel", () => {
  it("offers the apps on this PC in words, not as a permission name", () => {
    const out = html({});
    expect(out).toContain("Agent apps on this PC");
    expect(out).toContain("with your own account");
    expect(out).not.toContain(AGENT_APPS);
    expect(out).not.toContain("from the backend");
    expect(out).not.toContain("disabled");
  });

  it("asks for the company first when it is about one employee", () => {
    expect(html({}, "e1")).toContain("disabled");
    expect(html({ company_allows: true }, "e1")).not.toContain("disabled");
  });

  it("names what else comes into effect, and gives nothing before it is known", () => {
    const out = html({ company_allows: true }, "e1", [{ tool: "fs.write", label: "fs.write" }, { tool: "mcp.notes", label: "My notes" }]);
    expect(out).toContain("Write workspace files and My notes");
    expect(html({ company_allows: true }, "e1", null)).toContain("disabled");
  });
});

/** The way from the Marketplace to a hire: the hire dialog opens on the added agent, with its company's data. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";

const seen = vi.hoisted(() => ({ props: null as Record<string, unknown> | null }));
vi.mock("@/features/hire-from-profile/HireDialog", () => ({
  HireDialog: (props: Record<string, unknown>) => {
    seen.props = props;
    return null;
  },
}));
vi.mock("@/features/hire-by-describing/logic", () => ({ hireOrg: (companyId: string) => ({ company_id: companyId }) }));

import { queryKeys } from "@/lib/events";
import { HireAdded } from "./HireAdded";

describe("HireAdded", () => {
  it("starts at the name and AI of the agent that was just added", () => {
    const client = new QueryClient();
    client.setQueryData(queryKeys.orgView("c1", false), {});
    renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(HireAdded, { companyId: "c1", profileId: "builtin:writer", onClose: () => undefined })));
    expect(seen.props).toMatchObject({ open: true, org: { company_id: "c1" }, initial: { profileId: "builtin:writer", step: "details" } });
  });
});

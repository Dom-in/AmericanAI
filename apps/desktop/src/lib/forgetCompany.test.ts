import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { queryKeys } from "./events";
import { deletedCompanyId, forgetCompanyQueries, keyMentions } from "./forgetCompany";
import { forgetCompany } from "@/features/companies/company-delete";

const A = "11111111-1111-4111-8111-111111111111";
const B = "22222222-2222-4222-8222-222222222222";
const ADA = "33333333-3333-4333-8333-333333333333";
const BOB = "44444444-4444-4444-8444-444444444444";

function filled() {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } });
  client.setQueryData(queryKeys.companyList, [{ id: A }, { id: B }]);
  client.setQueryData(queryKeys.orgView(A, true), { employees: [{ employee: { id: ADA } }] });
  client.setQueryData(queryKeys.companyOverview(A), {});
  client.setQueryData(queryKeys.taskList({ company_id: A }), []);
  client.setQueryData(queryKeys.employeeProfile(ADA), {});
  client.setQueryData(["company-delete", A], {});
  client.setQueryData(queryKeys.companyOverview(B), {});
  client.setQueryData(queryKeys.employeeProfile(BOB), {});
  return client;
}
const keys = (client: QueryClient) => client.getQueryCache().getAll().map((q) => JSON.stringify(q.queryKey));

describe("forgetting a deleted company's queries", () => {
  it("finds an id as a key part, inside filter text and inside objects", () => {
    const ids = new Set([A]);
    expect(keyMentions(queryKeys.companyOverview(A), ids)).toBe(true);
    expect(keyMentions(queryKeys.taskList({ company_id: A }), ids)).toBe(true);
    expect(keyMentions(["x", { company: A }], ids)).toBe(true);
    expect(keyMentions(queryKeys.companyOverview(B), ids)).toBe(false);
    expect(keyMentions(queryKeys.companyList, ids)).toBe(false);
    // A short id is never found inside another word.
    expect(keyMentions(queryKeys.companyList, new Set(["a"]))).toBe(false);
  });

  it("drops every query about the company and its people, also when only the event names it", () => {
    const client = filled();
    forgetCompanyQueries(client, deletedCompanyId({ company_id: A, name: "Studio" })!);
    expect(keys(client).sort()).toEqual([queryKeys.companyList, queryKeys.companyOverview(B), queryKeys.employeeProfile(BOB)].map((k) => JSON.stringify(k)).sort());
    expect(client.getQueryData(queryKeys.companyList)).toEqual([{ id: B }]);
  });

  it("does not ask again about the deleted company when everything is read again", async () => {
    const client = filled();
    const askA = vi.fn(async () => ({}));
    const askB = vi.fn(async () => ({}));
    // Screens still open on both companies.
    const offA = new QueryObserver(client, { queryKey: queryKeys.companyOverview(A), queryFn: askA }).subscribe(() => {});
    const offB = new QueryObserver(client, { queryKey: queryKeys.companyOverview(B), queryFn: askB }).subscribe(() => {});
    forgetCompany(client, A, [ADA]);
    await client.invalidateQueries();
    expect(askA).not.toHaveBeenCalled();
    expect(askB).toHaveBeenCalled();
    offA();
    offB();
  });

  it("reads no company id from an event without one", () => {
    expect(deletedCompanyId(null)).toBeNull();
    expect(deletedCompanyId({ company_id: 3 })).toBeNull();
  });
});

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ConnectedPoolItem } from "@/features/company-wizard/types";
import { PROFILES, RESEARCHER, pendingApi } from "@/features/hire-from-profile/fixtures.test-data";
import type { DraftedJob } from "@/lib/api-jobs";
import { DescribeJobDialog, type DescribeApi, type DescribeJobDialogProps } from "./DescribeJobDialog";
import { basisText, canDraft, keptNotice, skipText, writerRef, writers } from "./logic";

const never = () => new Promise<never>(() => {});
const api: DescribeApi = { draftJob: never, listConnectedPool: never, hire: pendingApi };

function item(over: Partial<ConnectedPoolItem> = {}): ConnectedPoolItem {
  return {
    id: "a1/m",
    connection: "api_key",
    provider: "anthropic",
    provider_name: "Anthropic",
    account_id: "a1",
    account_name: "Work key",
    model_id: "m",
    display_name: "Model M",
    tier: "unrated",
    status: "ready",
    status_message: null,
    capabilities: { tools: "unknown", structured_output: "unknown", vision: "unknown" },
    context_window: null,
    ...over,
  };
}

const template: DraftedJob = {
  draft: { spec: RESEARCHER.spec, basis: { kind: "template", profile_id: RESEARCHER.id, title: "Researcher" }, unknown_tools: [] },
  ai: { status: "not_asked" },
};

const render = (over: Partial<DescribeJobDialogProps> = {}) =>
  renderToStaticMarkup(createElement(DescribeJobDialog, { api, companyId: "c1", companyName: "Acme", onClose: () => {}, onSaved: () => {}, ...over }));

describe("who can write the draft", () => {
  it("offers only ready AIs the app reaches itself", () => {
    const items = [item(), item({ id: "b", connection: "subscription" }), item({ id: "c", status: "sign_in_needed" as ConnectedPoolItem["status"] }), item({ id: "d", provider: "mock" }), item({ id: "e", connection: "local" })];
    expect(writers(items).map((i) => i.id)).toEqual(["a1/m", "e"]);
  });

  it("asks nobody unless one is picked", () => {
    expect(writerRef([item()], "")).toBeNull();
    expect(writerRef([item()], "a1/m")).toEqual({ provider: "anthropic", model_id: "m", account_id: "a1" });
  });

  it("needs words, not only signs", () => {
    expect(canDraft("  ?! ")).toBe(false);
    expect(canDraft("Пишу тексти")).toBe(true);
    expect(canDraft("x".repeat(2001))).toBe(false);
  });
});

describe("what the owner is told", () => {
  it("says that no AI was used and which job it is", () => {
    expect(basisText(template)).toContain("No AI was used");
    expect(basisText(template)).toContain("Researcher");
    expect(skipText(template.ai)).toBeNull();
  });

  it("says why the AI was not used, and whether a request was sent", () => {
    const before = skipText({ status: "not_used", why: "spending_limit", detail: null, request_sent: false });
    expect(before).toContain("spending limit");
    expect(before).not.toContain("request was sent");
    expect(skipText({ status: "not_used", why: "unusable", detail: null, request_sent: true })).toContain("may have cost money");
  });
});

describe("DescribeJobDialog", () => {
  it("starts with one question, and hides the AI choice when there is none to offer", () => {
    const html = render({ initialPool: [] });
    expect(html).toContain("What do you need help with?");
    expect(html).not.toContain("Which AI");
    expect(render({ initialPool: [item()] })).toContain("Which AI");
  });

  it("shows the draft as editable, with plain tool names and nothing granted", () => {
    const html = render({ initialPool: [], initialDrafted: template });
    expect(html).toContain("closest ready-made job");
    expect(html).toContain('value="Researcher"');
    expect(html).toContain("Search the web");
    expect(html).not.toContain("web.search");
    expect(html).toContain("Nobody is hired yet, and nothing is allowed yet.");
  });

  it("names tools the AI made up, and the purpose some jobs need", () => {
    const re = PROFILES.find((p) => p.spec.requires_authorisation);
    if (!re) throw new Error("fixture");
    const html = render({ initialPool: [], initialDrafted: { draft: { spec: re.spec, basis: { kind: "model" }, unknown_tools: ["bank.transfer"] }, ai: { status: "wrote", model: "Model M" } } });
    expect(html).toContain("Written by Model M");
    expect(html).toContain("bank.transfer");
    expect(html).toContain("state its purpose");
  });
});

describe("closing before the hire", () => {
  it("says the job was kept and how to hire for it later", () => {
    const [title, detail] = keptNotice("Researcher 2");
    expect(title).toBe('The job "Researcher 2" was kept');
    expect(detail).toBe('Nobody was hired. To hire for it later, choose "Describe the job", then "Pick a ready-made job".');
  });
});

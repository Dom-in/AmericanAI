/**
 * Rendering tests. The project runs vitest in a node environment without a DOM
 * library, so these render to static markup and inspect it; behaviour is
 * covered through the pure functions in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { E0, E1, E2, EMPTY_PAGE, NOW, PAGE, STATUSES, pendingApi } from "./fixtures.test-data";
import { ModelCatalog, ModelCatalogBody } from "./ModelCatalog";
import { ModelRow } from "./ModelRow";
import type { CatalogEntry, ModelPage } from "./types";

const noop = () => {};

function body(page: ModelPage = PAGE, statuses = STATUSES) {
  return renderToStaticMarkup(
    createElement(ModelCatalogBody, { api: pendingApi, now: () => NOW, pageSize: 50, initialPage: page, initialStatuses: statuses, accounts: [{ id: "acc-2", provider: "groq", name: "Groq free key" }], companies: null }),
  );
}

function row(e: CatalogEntry) {
  return renderToStaticMarkup(createElement(ModelRow, { entry: e, now: NOW, onFavourite: noop, onEnabled: noop, onLimits: noop, onEdit: noop, onRemove: noop }));
}

const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

describe("ModelCatalog", () => {
  it("shows only a loading state until the adapter answers", () => {
    const html = renderToStaticMarkup(createElement(ModelCatalog, { api: pendingApi, now: () => NOW }));
    expect(html).toContain('aria-label="Loading"');
    expect(html).not.toContain("mc-row");
    expect(html).not.toContain("Refresh from providers");
    expect(html).not.toContain("Add model manually");
  });
});

describe("ModelRow favourite star", () => {
  it("has one name and gives its state through aria-pressed", () => {
    const html = row(E0);
    const star = html.match(/<button[^>]*class="mc-star[^"]*"[^>]*>/)![0];
    expect(star).toContain(`aria-label="Favourite ${E0.display_name}"`);
    expect(star).toMatch(/aria-pressed="(true|false)"/);
    expect(html).not.toMatch(/(Add|Remove) [^"]* (to|from) favourites/);
  });
});

describe("ModelCatalogBody", () => {
  it("shows the toolbar, sync time, filters and paging", () => {
    const html = body();
    const t = text(html);
    expect(t).toContain("Refresh from providers");
    expect(t).toContain("Add model manually");
    expect(t).toContain("Last synced 5 minutes ago");
    expect(t).toContain("1–3 of 120");
    expect(html).toContain('aria-label="Search models"');
    for (const label of ["Vision", "Tools", "Structured output", "Reasoning", "Streaming", "Embeddings", "Rerank", "Favourites", "Enabled", "Available", "Local"]) expect(t).toContain(label);
    for (const sort of ["Name", "Context size", "Input price", "Newest", "Priority"]) expect(html).toContain(`>${sort}</option>`);
    expect(html).toContain('aria-label="Pages"');
    expect(html.match(/class="mc-row[ "]/g)?.length).toBe(3);
  });

  it("reports failed listings with the account name", () => {
    const t = text(body());
    expect(t).toContain("1 model list could not be read");
    expect(t).toContain("Groq (Groq free key)");
    expect(t).toContain("401 invalid key");
  });

  it("says never synced, and explains an empty catalogue", () => {
    const t = text(body(EMPTY_PAGE, []));
    expect(t).toContain("Never synced");
    expect(t).toContain("No models yet");
    expect(t).not.toContain("Pages");
  });
});

describe("ModelRow", () => {
  it("shows sizes, price with source and date, and capability chips", () => {
    const html = row(E0);
    const t = text(html);
    expect(t).toContain("200K");
    expect(t).toContain("64K");
    expect(t).toContain("$3.00 in · $15.00 out");
    expect(t).toContain("per million tokens");
    expect(t).toContain("from the provider, checked 2026-12-01");
    expect(html).toContain("mc-cap mc-cap-yes");
    expect(html).toContain("mc-cap mc-cap-no");
    expect(html).toContain("mc-cap mc-cap-unknown");
    expect(html).toMatch(/mc-cap-yes mc-cap-inferred[^>]*>.*?inferred from name/);
    expect(t).toContain("Paid");
    expect(t).not.toContain("New");
  });

  it("shows Unknown for missing price and sizes, a stated free tier, New and the owner's settings", () => {
    const html = row(E1);
    const t = text(html);
    expect(t).toContain("Price Unknown");
    expect(t).not.toMatch(/\$0/);
    expect(t).toContain("Context Unknown");
    expect(t).toContain("Free, daily limit");
    expect(t).toContain("1,000 requests per day");
    expect(html).toContain('href="https://example.com/limits"');
    expect(t).toContain("New");
    expect(html).toContain('aria-pressed="true"');
    expect(html).toMatch(/role="switch" aria-checked="false"/);
    expect(t).toContain("max 4.1K tokens per request");
    expect(t).toContain("priority 5");
  });

  it("shows currency, promotion caveat, unavailable date and manual controls", () => {
    const html = row(E2);
    const t = text(html);
    expect(t).toContain("2.00 EUR in · 6.00 EUR out");
    expect(t).toContain("Price in EUR");
    expect(t).toContain("promotion, can end");
    expect(t).toContain("Unavailable since 2026-12-02");
    expect(t).toContain("Added by you");
    expect(t).toContain("all accounts");
    expect(html).toContain('aria-label="Edit Euro Three"');
    expect(html).toContain('aria-label="Remove Euro Three"');
    expect(row(E0)).not.toContain("aria-label=\"Remove");
  });
});

describe("ModelCatalog in Polish", () => {
  afterEach(() => setLocale("en"));

  it("renders translated text with no missing keys", async () => {
    const enBody = body();
    const enRow = row(E1);
    await setLocale("pl");
    const plBody = body();
    const plRow = row(E1);
    expect(plBody).not.toBe(enBody);
    expect(plRow).not.toBe(enRow);
    expect(plBody).toContain("Odśwież od dostawców");
    for (const html of [plBody, plRow]) expect(html).not.toMatch(/modelCatalog\.\w/);
  });
});

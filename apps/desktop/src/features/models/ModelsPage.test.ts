/**
 * The models table says "Chat only" for a model reported unable to use tools (Ollama's /api/show),
 * because work always needs them. A model nobody reported on is not called chat only.
 * The test environment has no DOM, so the rendered markup is read.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { describe, expect, it } from "vitest";
import type { ModelEntry, Support } from "@/lib/api";
import { t } from "@/lib/i18n";
import { UNKNOWN_CAPABILITIES } from "@/lib/models";
import { ModelRow } from "./ModelsPage";

function row(tools: Support, reasoning: Support = "unknown", embeddings: Support = "unknown"): string {
  const model: ModelEntry = {
    account_id: "acc-1",
    info: { model_id: "qwen3.5:4b", display_name: "qwen3.5:4b", context_window: null, max_output_tokens: null, capabilities: { ...UNKNOWN_CAPABILITIES, tools, reasoning, embeddings }, pricing: null, size_bytes: null, details: null },
    overrides: { display_name: null, context_window: null, capabilities: null, pricing: null, disabled: false, strengths: [], tier: null },
    available: true,
    discovered_at: "2026-12-22T00:00:00Z",
    last_verified_at: null,
    account_name: "Ollama",
    provider: "ollama",
    provider_name: "Ollama",
    local: true,
    account_enabled: true,
  };
  const table = createElement("table", null, createElement("tbody", null, createElement(ModelRow, { model, index: 0, onOpen: () => {} })));
  return renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, createElement(MemoryRouter, null, table)));
}

describe("models table", () => {
  it("marks a model that cannot use tools as chat only, with why", () => {
    for (const html of [row("no"), row("no", "yes")]) {
      expect(html).toContain(t("models.chatOnly"));
      expect(html).toContain(t("models.chatOnlyTitle"));
    }
  });

  it("does not guess when tool use is not known, or says it can", () => {
    expect(row("unknown")).not.toContain(t("models.chatOnly"));
    expect(row("yes")).not.toContain(t("models.chatOnly"));
    // An embedding model does not chat either.
    expect(row("no", "no", "yes")).not.toContain(t("models.chatOnly"));
  });
});

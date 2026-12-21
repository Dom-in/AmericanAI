/** The model the chat header names, and practice-mode replies on the model chat page. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import type { ConversationMessage, ModelEntry } from "@/lib/api";
import { setLocale } from "@/lib/i18n";
import { MessageView } from "@/features/workspace/MessageView";
import { offeredModel } from "@/lib/modelName";
import { modelName } from "./data";

const entry = (model_id: string, display_name: string, provider: string, account_id = "a") => ({ account_id, provider, account_name: "x", info: { model_id, display_name } }) as unknown as ModelEntry;

afterEach(() => setLocale("en"));

describe("the model named in the chat header", () => {
  const models = [entry("mock-fast", "mock-fast", "mock", "t"), entry("gpt-4o", "GPT-4o", "open_ai")];

  it("is practice mode by its plain name, never mock-fast", async () => {
    expect(modelName(models, "mock-fast", "t")).toBe("Practice mode (not a real AI)");
    expect(modelName(undefined, "mock-fast", null, "mock"), "also before the list is loaded").toBe("Practice mode (not a real AI)");
    await setLocale("pl");
    expect(modelName(models, "mock-fast", "t")).toBe("Tryb próbny (nie prawdziwa AI)");
  });

  it("is the listed name of a real model, or its id when it is not listed", () => {
    expect(modelName(models, "gpt-4o", "a")).toBe("GPT-4o");
    expect(modelName(models, "unknown")).toBe("unknown");
  });
});

describe("a model offered when hiring", () => {
  it("is practice mode by name, without the backend's own label", async () => {
    await setLocale("pl");
    expect(offeredModel({ provider: "mock", display_name: "mock-fast", source_label: "Mock (offline test provider), Practice" })).toEqual({ name: "Tryb próbny (nie prawdziwa AI)", source: null });
  });

  it("is a real model with where it is offered", () => {
    expect(offeredModel({ provider: "anthropic", display_name: "Claude", source_label: "Anthropic, Work key" })).toEqual({ name: "Claude", source: "Anthropic, Work key" });
  });
});

describe("a practice-mode reply on the model chat page", () => {
  const message = (role: "user" | "assistant", text: string) => ({ id: "m", conversation_id: "c", seq: 1, role, content: [{ type: "text", text }], created_at: "2026-12-20T10:00:00Z", reply: null, error: null }) as unknown as ConversationMessage;
  const html = (m: ConversationMessage) => renderToStaticMarkup(createElement(MemoryRouter, null, createElement(MessageView, { message: m, switchedFrom: null })));

  it("is shown in the owner's language", async () => {
    await setLocale("pl");
    const out = html(message("assistant", "[mock:mock-fast] Practice mode: this is not a real AI. Nothing read your message, so this is not an answer."));
    expect(out).toContain("Tryb próbny: to nie jest prawdziwa AI");
    expect(out).not.toContain("[mock:");
  });

  it("leaves the owner's own words alone", () => {
    expect(html(message("user", "[mock:x] my text"))).toContain("[mock:x] my text");
  });
});

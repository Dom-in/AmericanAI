/**
 * Vendors whose API keys cost nothing to create, with their free-tier facts.
 *
 * Copied only from sourced repo docs; each entry names its doc and the date
 * the vendor's page was checked. Do not add a vendor from memory: add it to
 * docs/integrations/MUST_SUPPORT.md or a provider sheet first, with a source.
 * A paid service is never listed. Limits change: the UI labels them
 * "May change".
 *
 * Current entries come from the provider sheets (MUST_SUPPORT.md had no
 * "Free keys" section when this was written).
 */
import type { FreeKeyProvider } from "./types";

export const FREE_KEY_PROVIDERS: readonly FreeKeyProvider[] = [
  {
    kind: "gemini",
    name: "Google AI Studio (Gemini API)",
    create_key_url: "https://aistudio.google.com/docs/api-key",
    steps: [
      "Sign in to Google AI Studio with your Google account.",
      "Create an API key. Every key belongs to a Google Cloud project, which holds its quotas.",
      "Copy the key.",
    ],
    free_tier: "Free input and output tokens on some Gemini models (several Flash, Flash-Lite, Live and TTS models), with much lower limits than paid. Pro-class models are not free.",
    data_use: "On the free tier, Google says your content is used to improve its products. On the paid tier it is not. Do not send private or client data on a free key.",
    caveat: "Limits are per project, not per key; the daily count resets at midnight Pacific time. Some projects need verification before they can use the free tier. Model availability is subject to change.",
    source_url: "https://aistudio.google.com/docs/pricing",
    source_doc: "docs/integrations/providers/gemini.md",
    checked: "2026-12-18",
  },
  {
    kind: "open_router",
    name: "OpenRouter",
    create_key_url: "https://openrouter.ai/docs/api-reference/authentication",
    steps: [
      "Sign in to OpenRouter with your account.",
      "Create an API key in your account settings. It starts with \"sk-or-v1-\".",
      "Copy the key.",
    ],
    free_tier: "Models whose id ends in \":free\" cost nothing: 20 requests a minute, and 50 requests a day (1000 a day once you have ever bought at least 10 credits). Other models use prepaid credits.",
    data_use: "Not documented in our OpenRouter provider sheet (unconfirmed). Requests are passed to the companies that serve each model; check the model's page on OpenRouter before sending private data.",
    caveat: "A free variant is a promotion per model and can be removed at any time. A negative credit balance can block even free models.",
    source_url: "https://openrouter.ai/docs/api-reference/limits",
    source_doc: "docs/integrations/providers/openrouter.md",
    checked: "2026-12-18",
  },
];

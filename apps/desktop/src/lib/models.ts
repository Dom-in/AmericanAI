/** Pure helpers over the model registry: filtering, capability labels, picker grouping. */
import type { Capabilities, CapabilityKey, ModelEntry, ProviderKind, Support } from "./api";
import { localizeFields } from "@/lib/i18n";

export const CAPABILITIES: readonly { key: CapabilityKey; label: string; short: string }[] = [
  { key: "tools", label: "Tool use", short: "Tools" },
  { key: "vision", label: "Vision (image input)", short: "Vision" },
  { key: "structured_output", label: "Structured output", short: "JSON" },
  { key: "reasoning", label: "Extended reasoning", short: "Reasoning" },
  { key: "streaming", label: "Streaming", short: "Stream" },
  { key: "audio_input", label: "Audio input", short: "Audio" },
  { key: "embeddings", label: "Embeddings", short: "Embed" },
];

export const SUPPORT_LABEL: Record<Support, string> = { yes: "Yes", no: "No", unknown: "Unknown" };
for (const c of CAPABILITIES) localizeFields(c, `lib.capability.${c.key}`, ["label", "short"]);
localizeFields(SUPPORT_LABEL, "lib.support", ["yes", "no", "unknown"]);

export const UNKNOWN_CAPABILITIES: Capabilities = {
  streaming: "unknown",
  tools: "unknown",
  vision: "unknown",
  structured_output: "unknown",
  embeddings: "unknown",
  audio_input: "unknown",
  reasoning: "unknown",
};

export interface ModelFilter {
  search: string;
  provider: ProviderKind | "all";
  /** Only models where this capability is a known "yes". */
  capability: CapabilityKey | "any";
  localOnly: boolean;
  /** Pricing is known and zero. Unknown pricing is not free. */
  freeOnly: boolean;
  /** Include models that are disabled or missing from the latest listing. */
  includeInactive: boolean;
}

export const DEFAULT_MODEL_FILTER: ModelFilter = {
  search: "",
  provider: "all",
  capability: "any",
  localOnly: false,
  freeOnly: false,
  includeInactive: true,
};

export function isFree(m: ModelEntry): boolean {
  return m.info.pricing != null && m.info.pricing.input_per_mtok === 0 && m.info.pricing.output_per_mtok === 0;
}

/** A model the picker may offer: listed, not disabled, on an enabled account. */
export function isSelectable(m: ModelEntry): boolean {
  return m.available && !m.overrides.disabled && m.account_enabled;
}

export function filterModels(models: readonly ModelEntry[], f: ModelFilter): ModelEntry[] {
  const terms = f.search.toLowerCase().split(/\s+/).filter(Boolean);
  return models.filter((m) => {
    if (f.provider !== "all" && m.provider !== f.provider) return false;
    if (f.capability !== "any" && m.info.capabilities[f.capability] !== "yes") return false;
    if (f.localOnly && !m.local) return false;
    if (f.freeOnly && !isFree(m)) return false;
    if (!f.includeInactive && !isSelectable(m)) return false;
    if (terms.length === 0) return true;
    const haystack = `${m.info.model_id} ${m.info.display_name} ${m.account_name} ${m.provider_name} ${m.overrides.strengths.join(" ")}`.toLowerCase();
    return terms.every((t) => haystack.includes(t));
  });
}

export interface ModelGroup {
  accountId: string;
  accountName: string;
  providerName: string;
  provider: ProviderKind;
  models: ModelEntry[];
}

/** Models grouped by account, in the order given. */
export function groupByAccount(models: readonly ModelEntry[]): ModelGroup[] {
  const groups = new Map<string, ModelGroup>();
  for (const m of models) {
    let g = groups.get(m.account_id);
    if (!g) {
      g = { accountId: m.account_id, accountName: m.account_name, providerName: m.provider_name, provider: m.provider, models: [] };
      groups.set(m.account_id, g);
    }
    g.models.push(m);
  }
  return [...groups.values()];
}

export const modelKey = (accountId: string, modelId: string) => `${accountId}\u0000${modelId}`;

export function findModel(models: readonly ModelEntry[], accountId: string | null, modelId: string | null): ModelEntry | undefined {
  if (!accountId || !modelId) return undefined;
  return models.find((m) => m.account_id === accountId && m.info.model_id === modelId);
}

/** Parse a comma-separated strengths field into trimmed, unique, lower-case tags. */
export function parseStrengths(input: string): string[] {
  const seen = new Set<string>();
  for (const part of input.split(",")) {
    const tag = part.trim().toLowerCase();
    if (tag) seen.add(tag);
  }
  return [...seen];
}

/** Parse an optional non-negative number field. `""` -> null, invalid -> "invalid". */
export function parseOptionalNumber(input: string): number | null | "invalid" {
  const s = input.trim();
  if (s === "") return null;
  const n = Number(s);
  return Number.isFinite(n) && n >= 0 ? n : "invalid";
}

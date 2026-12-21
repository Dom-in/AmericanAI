/**
 * What the owner reads for a model: its listed name, and the built-in practice
 * mode by that name, never by its model ids ("mock-fast").
 */
import type { ModelEntry } from "@/lib/api";
import { t } from "@/lib/i18n";

export function modelName(models: readonly ModelEntry[] | undefined, modelId: string, accountId: string | null = null, provider: string | null = null): string {
  const m = models?.find((x) => x.info.model_id === modelId && (accountId === null || x.account_id === accountId)) ?? models?.find((x) => x.info.model_id === modelId);
  if ((m?.provider ?? provider) === "mock") return t("chat.practiceMode");
  return m?.info.display_name ?? modelId;
}

/** A model offered for hiring (`provider` is the kind): practice mode by that name, and no backend label beside it. */
export function offeredModel(m: { provider: string; display_name: string; source_label: string }): { name: string; source: string | null } {
  return m.provider === "mock" ? { name: t("chat.practiceMode"), source: null } : { name: m.display_name, source: m.source_label };
}

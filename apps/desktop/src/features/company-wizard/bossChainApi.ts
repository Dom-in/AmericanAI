/**
 * Lets the shared FallbackChainEditor edit the boss's chain before the
 * company exists. The editor talks to a `FallbackChainApi` keyed by employee
 * id; this adapter answers for the draft boss (DRAFT_BOSS_ID):
 *
 * - getChain / listModels: the wizard's draft chain and its connected pool;
 * - checkEligibility / proposeChain: forwarded to the wizard's adapter for the CEO position;
 * - saveChain: keeps the chain in the wizard (nothing is written to the backend
 *   until "Create company"). The wizard also receives every edit through the
 *   editor's onChange and hides "Apply to whole company", so a save is optional.
 */
import { t } from "@/lib/i18n";
import type { ChainContext, FallbackChainApi } from "@/features/fallback-blocks/types";
import { DRAFT_BOSS_ID, toModelOptions } from "./logic";
import type { BossChoice, ChainStep, CompanyWizardApi, ConnectedPoolItem } from "./types";

export interface BossChainSource {
  /** Read at call time, so the adapter's identity can stay stable while the draft changes. */
  current(): { boss: BossChoice | null; bossName: string; chain: ChainStep[] | null; pool: readonly ConnectedPoolItem[] };
  save(steps: ChainStep[]): void;
}

export function createBossChainApi(api: CompanyWizardApi, source: BossChainSource): FallbackChainApi {
  return {
    getChain: async (): Promise<ChainContext> => {
      const { bossName, chain } = source.current();
      return { employee: { id: DRAFT_BOSS_ID, name: bossName, role_label: "CEO" }, chain: chain ? { version: 1, employee_id: DRAFT_BOSS_ID, steps: chain } : null, version: null };
    },
    listModels: async () => toModelOptions(source.current().pool),
    checkEligibility: (_employeeId, chain) => api.checkEligibility("ceo", chain),
    proposeChain: async () => {
      const { boss } = source.current();
      if (!boss) throw new Error(t("companyWizard.chooseBossFirst"));
      return api.proposeChain("ceo", boss);
    },
    saveChain: async (_employeeId, chain) => {
      source.save(chain.steps);
      return { saved: 1, skipped: [] };
    },
  };
}

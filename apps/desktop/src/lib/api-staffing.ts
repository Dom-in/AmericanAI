/**
 * Staffing commands (src-tauri commands/staffing*.rs, aai-staffing): the
 * adapters the fallback block editor and the "New company" wizard talk
 * through, and the owner's inbox of boss proposals. Same mirroring rules as
 * `api.ts`; the shapes are in features/fallback-blocks/types.ts and
 * features/company-wizard/types.ts.
 */
import type { ChainContext, ChainProposal, EligibilityReport, FallbackChain, FallbackChainApi, ModelOption, SaveResult, SaveScope } from "@/features/fallback-blocks/types";
import type { BossAppChoice, BossChoice, CompanyWizardApi, ConnectedPool, CreateCompanyRequest, CreatedCompany, Position, Tier, WizardTemplate } from "@/features/company-wizard/types";
import { api, call, type CompanyId, type EmployeeId, type IsoDateTime } from "./api";

/** `BossSetupMode`. */
export type BossSetupMode = "ask_me" | "auto_within_rules" | "off";

/** `ProposalStatus`. */
export type BossProposalStatus = "pending" | "applied" | "approved" | "declined" | "rejected";

/** `BossProposal`: a boss's proposed model and fallback chain for one hire. */
export interface BossProposal {
  id: string;
  company_id: CompanyId;
  boss_id: EmployeeId;
  hire_id: EmployeeId;
  chain: FallbackChain;
  reason: string;
  status: BossProposalStatus;
  problems: string[];
  chain_version: number | null;
  created_at: IsoDateTime;
  decided_by: string | null;
  decided_at: IsoDateTime | null;
  decision_note: string | null;
}

/** The block editor's adapter. One object, so the editor does not reload. */
export const fallbackChainApi: FallbackChainApi = {
  getChain: (employeeId: string) => call<ChainContext>("staffing_get_chain", { employeeId }),
  saveChain: (employeeId: string, chain: FallbackChain, scope: SaveScope, expectedVersion: number | null, acceptWarnings = false) =>
    call<SaveResult>("staffing_save_chain", { employeeId, chain, scope, expectedVersion, acceptWarnings }),
  proposeChain: (employeeId: string) => call<ChainProposal>("staffing_propose_chain", { employeeId }),
  listModels: () => call<ModelOption[]>("staffing_model_options"),
  checkEligibility: (employeeId: string, chain: FallbackChain) => call<EligibilityReport>("staffing_check_chain", { employeeId, chain }),
};

/** The "New company" wizard's adapter. */
export const companyWizardApi: CompanyWizardApi = {
  listTemplates: async (): Promise<WizardTemplate[]> =>
    (await api.companyTemplates()).map((t) => ({ id: t.id, name: t.name, icon: t.icon, description: t.description, mission: null, headcount: t.headcount, departments: t.departments })),
  listConnectedPool: () => call<ConnectedPool>("staffing_connected_pool"),
  listBossApps: () => call<BossAppChoice[]>("boss_app_choices"),
  checkEligibility: (position: Position, chain: FallbackChain) => call<EligibilityReport>("staffing_check_draft_chain", { position, chain }),
  rateModel: async (provider: string, modelId: string, tier: Tier): Promise<void> => {
    await call<unknown>("staffing_set_tier", { provider, modelId, tier, note: "" });
  },
  proposeChain: (position: Position, boss: BossChoice) => call<ChainProposal>("staffing_propose_draft_chain", { position, boss }),
  createCompany: (request: CreateCompanyRequest) => call<CreatedCompany>("company_create_with_boss", { request }),
};

/** The boss on a coding app (src-tauri commands/ext_agents.rs `boss_app_*`). */
export const bossAppApi = {
  choices: () => call<BossAppChoice[]>("boss_app_choices"),
  /** The coding app a boss plans and answers in, or null. */
  of: (employeeId: EmployeeId) => call<string | null>("boss_app_of", { employeeId }),
  /** Put the company's boss on a coding app, or back on AI accounts (null). The owner only. */
  set: (companyId: CompanyId, agentId: string | null) => call<null>("boss_app_set", { companyId, agentId }),
};

export const staffingApi = {
  bossProposals: (companyId: CompanyId) => call<BossProposal[]>("staffing_list_boss_proposals", { companyId }),
  decideBossProposal: (proposalId: string, approve: boolean, note: string) => call<BossProposal>("staffing_decide_boss_proposal", { proposalId, approve, note }),
  bossSetup: (companyId: CompanyId) => call<BossSetupMode>("staffing_get_boss_setup", { companyId }),
  setBossSetup: (companyId: CompanyId, mode: BossSetupMode) => call<BossSetupMode>("staffing_set_boss_setup", { companyId, mode }),
};

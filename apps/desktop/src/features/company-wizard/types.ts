/**
 * "New company" wizard: data shapes and the adapter it talks through.
 *
 * Field names are snake_case and mirror crates/aai-staffing:
 * - `Tier`, `Position`, `IneligibleReason`, `Eligibility` (tier.rs, position.rs, eligibility.rs)
 * - `EligibilityReport`, `ChainProposal`, the chain JSON (check.rs, propose.rs, CHAIN_FORMAT.md),
 *   reused from features/fallback-blocks/types.ts so the boss's chain is the same format the
 *   block editor saves.
 * - `ConnectionKind` and `PoolStatus` use the serde strings of `aai_staffing::ConnectionKind` and
 *   `aai_staffing::ConnectionStatus` (pool.rs); `BossStaffingMode` those of
 *   `aai_staffing::BossSetupMode` (boss.rs).
 *
 * `ConnectedPoolItem` and `ConnectedPool` are a flattened `PoolEntry` / `ConnectedPool` (pool.rs);
 * the adapter does the flattening. `BossChoice` (which pool model is the boss) is the wizard's own
 * type: it is not the crate's `BossAssignment`, which is a boss's proposal for one hire.
 */
import type { ChainProposal, EligibilityReport, FallbackChain, Tier } from "@/features/fallback-blocks/types";

export type { ChainProposal, ChainStep, EligibilityReport, FallbackChain, StepEligibility, Tier } from "@/features/fallback-blocks/types";

/** A position in the hierarchy (`aai_staffing::Position`). */
export type Position = "ceo" | "director" | "manager" | "specialist";

/** How a connection reaches the vendor (`aai_staffing::ConnectionKind`). */
export type ConnectionKind =
  /** An API key from the vendor's developer console. */
  | "api_key"
  /** The owner's own subscription, signed in through the vendor's official app or CLI. */
  | "subscription"
  /** A model served on this computer or the local network. */
  | "local";

/** `aai_staffing::Support`. */
export type Support = "yes" | "no" | "unknown";

/** Whether a connected model can be used right now (`aai_staffing::ConnectionStatus`). Only `ready` may be used. */
export type PoolStatus =
  /** Signed in, enabled and the model is listed. */
  | "ready"
  /** The sign-in or key is missing, expired or rejected. */
  | "needs_sign_in"
  /** A usage limit or the credit is used up for now. */
  | "limit_reached"
  /** The model is missing from the latest listing, or the service is down. */
  | "unavailable"
  /** Turned off by the owner. */
  | "disabled";

/** One model on one connection, as connected in the Agents tab. */
export interface ConnectedPoolItem {
  /** Stable id of this (connection, model) pair. */
  id: string;
  connection: ConnectionKind;
  /** Provider kind in snake_case, e.g. "anthropic", "ollama". */
  provider: string;
  provider_name: string;
  account_id: string;
  /** The connection's name as the owner sees it, e.g. "Work key" or "Signed in as ada@example.com". */
  account_name: string;
  model_id: string;
  display_name: string;
  /** The owner's staffing tier for this model. */
  tier: Tier;
  status: PoolStatus;
  /** Plain words about the status, when there is something to say. */
  status_message: string | null;
  capabilities: { tools: Support; structured_output: Support; vision: Support };
  context_window: number | null;
}

/** Everything connected in the Agents tab. */
export interface ConnectedPool {
  items: ConnectedPoolItem[];
  /** When the pool was read (ISO 8601). */
  checked_at: string;
}

/** A company template, as offered by `aai_org::templates`. */
export interface WizardTemplate {
  id: string;
  name: string;
  /** Icon word from the template (features/companies/TemplateIcon); absent for older adapters. */
  icon?: string;
  description: string;
  mission: string | null;
  headcount: number;
  departments: string[];
}

/** What step 1 collects. */
export interface CompanyBasics {
  name: string;
  mission: string;
  /** Null for a blank company. */
  template_id: string | null;
}

/** Who the boss is: one connected model on one connection. */
export interface BossChoice {
  pool_item_id: string;
  connection: ConnectionKind;
  provider: string;
  account_id: string;
  model_id: string;
}

/** The "Boss sets up models and fallbacks" setting (`aai_staffing::BossSetupMode`). */
export type BossStaffingMode =
  /** The boss proposes hires, models and fallbacks; the owner approves each one. */
  | "ask_me"
  /** The boss applies them itself, within the rules the app enforces. */
  | "auto_within_rules"
  /** The boss does not touch models or fallbacks; the owner sets them. */
  | "off";

/** Why a coding app cannot be the boss (`aai_app::boss_app::BossAppBlock`). */
export type BossAppBlock = "terminal_only" | "no_chat" | "turned_off" | "not_signed_in" | "not_installed";

/**
 * A coding app signed in with the owner's own account, as the boss pickers show it
 * (`aai_app::boss_app::BossAppChoice`). The boss plans and answers in it instead of a model.
 */
export interface BossAppChoice {
  agent_id: string;
  /** The app, e.g. "Claude Code". */
  app: string;
  /** The account as the owner named it, or the built-in app's English name. */
  label: string;
  /** The built-in app it is, while it keeps that app's name: shown in the owner's language. */
  preset?: string | null;
  /** Whose plan it uses, e.g. "Claude"; null when unknown. */
  plan_of: string | null;
  can_be_boss: boolean;
  block: BossAppBlock | null;
  /** Why not, in the backend's English, when `block` is set. */
  reason: string | null;
}

export interface CreateCompanyRequest {
  basics: CompanyBasics;
  /** The boss's model; null when the boss works in a coding app. */
  boss: BossChoice | null;
  /** The coding app the boss works in instead of a model. */
  boss_app: string | null;
  /**
   * The boss's chain. Its `employee_id` is DRAFT_BOSS_ID (the nil UUID) because the CEO does not
   * exist yet; the backend swaps in the real CEO id before validating and saving it.
   */
  boss_chain: FallbackChain;
  boss_staffing_mode: BossStaffingMode;
  /** The owner saw the warnings about the boss's models (listed on review) and keeps them. */
  accept_warnings: boolean;
  /** The boss's job title in the owner's language; the backend falls back to English without it. */
  boss_title: string;
}

export interface CreatedCompany {
  company_id: string;
  name: string;
  /** Employees hired from the template, the boss included. */
  hired: number;
}

/**
 * Everything the wizard needs from the outside world. Passed in as a prop so
 * the wizard has no knowledge of Tauri commands; see README.md for wiring.
 */
export interface CompanyWizardApi {
  listTemplates(): Promise<WizardTemplate[]>;
  listConnectedPool(): Promise<ConnectedPool>;
  /** Coding apps signed in with the owner's own account, and which can be the boss. */
  listBossApps(): Promise<BossAppChoice[]>;
  /**
   * May a new employee in `position` use the Try blocks of `chain`? Steps are
   * keyed by step id. The wizard also uses it to rate every pool item for the
   * CEO seat, with one Try step per item whose id is the pool item id.
   */
  checkEligibility(position: Position, chain: FallbackChain): Promise<EligibilityReport>;
  /** Save the owner's own rating of a model. It counts for every employee, not only for this boss. */
  rateModel(provider: string, modelId: string, tier: Tier): Promise<void>;
  /** "Auto set up" for the boss's chain, from connected models only. Never saved by itself. */
  proposeChain(position: Position, boss: BossChoice): Promise<ChainProposal>;
  createCompany(request: CreateCompanyRequest): Promise<CreatedCompany>;
}

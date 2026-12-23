/**
 * Hire from a job profile: types.
 *
 * The first half mirrors `crates/aai-jobs` (and the parts of aai-org and
 * aai-staffing it refers to) as serde serialises them: snake_case fields and
 * snake_case enum strings. Check them against the crate before wiring; any
 * difference belongs in the adapter, not here.
 *
 * The second half (`HireOrg`, `EligibleModel`, `HireRequest`, `HireOutcome`,
 * `SuggestedHire`, `HireApi`) is what the screens need from the app. The
 * crates do not define these shapes yet; README.md says which Rust calls they
 * should be built from.
 */

// ---- aai-jobs / aai-org / aai-core mirrors ----------------------------------

/** `aai_jobs::MinTier`: the least capable model a job may run on. */
export type MinTier = "frontier" | "strong" | "standard" | "light";
export const MIN_TIERS: readonly MinTier[] = ["frontier", "strong", "standard", "light"];

/** `aai_staffing::Tier`: a model's rating. "unrated" means nobody rated it yet. */
export type ModelTier = MinTier | "unrated";

/** `aai_core::ApprovalPolicy`. */
export type ApprovalPolicy = "always_ask" | "ask_for_high_risk" | "allow_within_limits";
export const APPROVAL_POLICIES: readonly ApprovalPolicy[] = ["always_ask", "ask_for_high_risk", "allow_within_limits"];

/** `aai_jobs::ProfileOrigin`. */
export type ProfileOrigin = "built_in" | "custom";

/** `aai_org::Skill`: level 1 (novice) to 5 (expert). */
export interface Skill {
  name: string;
  level: number;
}

/** `aai_jobs::JobSpec`: the editable content of a profile. */
export interface JobSpec {
  title: string;
  summary: string;
  duties: string[];
  skills: Skill[];
  /** Tool ids; see `KNOWN_TOOLS`. */
  tools: string[];
  approval_policy: ApprovalPolicy;
  min_tier: MinTier;
  needs_vision: boolean;
  /** The system-prompt section: how the job is done, and its rules (Markdown). */
  instructions: string;
  /** What the finished work looks like (the report format). */
  deliverable: string;
  keywords: string[];
  /** Work needs the owner's stated purpose and rights confirmation first. */
  requires_authorisation: boolean;
}

/** `aai_jobs::JobProfile`. */
export interface JobProfile {
  /** `builtin:<slug>` or `custom:<uuid>`. */
  id: string;
  origin: ProfileOrigin;
  cloned_from: string | null;
  /** Edit counter for optimistic concurrency; always 1 for built-ins. */
  version: number;
  spec: JobSpec;
}

/** `aai_jobs::PolicyFlag` (internally tagged by `kind`). */
export type PolicyFlag = { kind: "tool_not_allowed"; tool: string; reason: string } | { kind: "looser_approval"; reason: string };

/** `aai_jobs::AnalysisPurpose`. Nothing else is offered. */
export type AnalysisPurpose = "interoperability" | "security_research" | "debugging" | "compatibility";
export const ANALYSIS_PURPOSES: readonly AnalysisPurpose[] = ["interoperability", "security_research", "debugging", "compatibility"];

/** `aai_org::ModelPolicy`. */
export interface ModelPolicy {
  preferred_tier: number;
  requires_tools: boolean;
  requires_vision: boolean;
  requires_long_context: boolean;
  preferred_models: string[];
  max_cost_per_task_usd: number | null;
  allow_local_only: boolean;
}

/** `aai_org::RecruitmentRequest`, the fields the screens read. */
export interface RecruitmentRequest {
  company_id: string;
  requested_by: string | null;
  title: string;
  name: string | null;
  role_kind: "ceo" | "director" | "manager" | "specialist";
  department_id: string | null;
  description: string;
  required_skills: Skill[];
  responsibilities: string[];
  tool_permissions: string[];
  model_policy: ModelPolicy;
  justification: string;
}

/** `aai_jobs::HireProposal`: a hire built from a profile, waiting for the owner. */
export interface HireProposal {
  profile_id: string;
  profile_title: string;
  profile_version: number;
  company_id: string;
  department_id: string | null;
  request: RecruitmentRequest;
  min_tier: MinTier;
  needs_vision: boolean;
  approval_policy: ApprovalPolicy;
  requires_authorisation: boolean;
  tools_withheld: string[];
  policy_flags: PolicyFlag[];
  /** Always true. */
  requires_owner_approval: boolean;
}

/** `aai_org::tools::STANDARD`, in the crate's order. */
export const STANDARD_TOOLS: readonly string[] = [
  "fs.read",
  "fs.write",
  "code.search",
  "shell.run",
  "git",
  "build.run",
  "tests.run",
  "web.search",
  "web.fetch",
  "browser",
  "docs.write",
  "data.analyze",
  "image.generate",
  "security.scan",
  "db.query",
  "deploy",
  "task.manage",
  "message.send",
];

/**
 * `aai_jobs::tools::retools::ALL`: the static reverse-engineering grants a profile may list. There is
 * one, `re.analyze` (`aai_retools::perm::RE_ANALYZE`), which every `re.*` tool requires.
 */
export const RE_TOOLS: readonly string[] = ["re.analyze"];

/**
 * `aai_retools::TOOL_IDS`: the tools the `re.analyze` grant unlocks. Display only: a profile
 * cannot list these ids (they are not in `KNOWN_TOOLS`).
 */
export const RE_TOOL_IDS: readonly string[] = ["re.identify", "re.headers", "re.strings", "re.hexdump", "re.entropy", "re.diff", "re.archive_list", "re.tools_detect"];

/** `aai_jobs::tools::researchkit::ALL`: the research notebook. */
export const RESEARCH_TOOLS: readonly string[] = ["research.notebook"];

/** `aai_jobs::tools::known_tools()`: every tool id a profile may name. */
export const KNOWN_TOOLS: readonly string[] = [...STANDARD_TOOLS, ...RE_TOOLS, ...RESEARCH_TOOLS];

/** Limits from `aai_jobs::profile` and `aai_jobs::authorisation`. */
export const LIMITS = {
  title: 80,
  summary: 600,
  line: 400,
  duties: 20,
  skills: 16,
  keywords: 60,
  instructions: 12_000,
  deliverable: 4_000,
  statementMin: 15,
  statementMax: 2_000,
} as const;

// ---- What the screens need from the app ---------------------------------------

export interface DepartmentOption {
  id: string;
  name: string;
}

export interface ManagerOption {
  id: string;
  name: string;
  /** Job title, e.g. "CEO" or "Head of Research". */
  title: string;
  /** `null` for company-wide bosses (the CEO), who can manage anyone. */
  department_id: string | null;
}

/** The company the hire is for. The caller already has this data (company and team queries). */
export interface HireOrg {
  company_id: string;
  company_name: string;
  departments: DepartmentOption[];
  managers: ManagerOption[];
}

/** One model offered for a hire, with the backend's verdict (aai-staffing eligibility). */
/** `aai_app::jobs::ToolsTested`. */
export interface ToolsTested {
  passed: boolean;
  at: string;
}

/** `aai_app::jobs::CheckCost`: what one check costs, said before the click. */
export type CheckCost = { kind: "free" } | { kind: "plan" } | { kind: "usd"; at_most: number } | { kind: "unknown" };

/** `aai_app::jobs::ToolCheckRun`. */
export type ToolCheckRun =
  | { status: "checked"; tested: ToolsTested }
  /** Nothing was learned about the model. `why` is an `AiSkip`. */
  | { status: "not_checked"; why: string; detail: string | null; request_sent: boolean };

export interface EligibleModel {
  provider: string;
  model_id: string;
  /** The connection (gateway account or local account) the model is offered on. */
  account_id: string;
  display_name: string;
  /** e.g. "Anthropic, Work key". */
  source_label: string;
  tier: ModelTier;
  vision: boolean;
  local: boolean;
  eligible: boolean;
  /** Not eligible only because nobody has rated it yet: the person hiring may choose it, told so (`accept_unrated`). */
  unrated_choice: boolean;
  /** Not eligible, but only advice is against it (`reason` says what may not work): the owner may choose it, warned (`accept_warnings`). Absent from older backends. */
  warning_choice?: boolean;
  /** Nobody knows whether it can use tools, or the last check failed, and only that (and perhaps a missing rating) is against it: the person may have it checked (`HireApi.checkTools`). */
  can_check_tools: boolean;
  /** The last such check, when that is what counts. Apart from what the provider reports. */
  tools_tested: ToolsTested | null;
  /** What a check would cost, when one may be asked for. */
  check_cost?: CheckCost | null;
  /** Plain-language reason when not eligible. */
  reason: string | null;
}

/** One model on one account; the hire's chain starts with a Try block on exactly this account. */
export interface ModelRef {
  provider: string;
  model_id: string;
  account_id: string;
}

/** The owner's stated purpose for a profile with `requires_authorisation`. */
export interface StatedPurpose {
  purpose: AnalysisPurpose;
  statement: string;
  rights_confirmed: boolean;
}

/** What the owner confirmed in the Hire dialog. */
export interface HireRequest {
  profile_id: string;
  profile_version: number;
  company_id: string;
  department_id: string | null;
  /** `null`: the department's head (the backend decides). */
  manager_id: string | null;
  /** `null`: a generated persona name. */
  name: string | null;
  model: ModelRef;
  /** Required when the profile has `requires_authorisation`. */
  stated_purpose: StatedPurpose | null;
  /** The person was told that `model` is not rated yet and chose it anyway. */
  accept_unrated: boolean;
  /** The person was shown what may not work with `model` and chose it anyway. */
  accept_warnings: boolean;
}

/** Result of a hire, after `Recruiter::evaluate` / `execute` (aai-org `RecruitmentDecision`). */
export type HireOutcome =
  | { status: "hired"; employee_id: string; employee_name: string; tools_withheld: string[] }
  | { status: "use_existing"; employee_id: string; employee_name: string; reason: string }
  | { status: "needs_approval"; reason: string }
  | { status: "denied"; reason: string };

export type SuggestionSource = "ceo" | "assistant" | "planner" | "manager";

/** A hire proposed by the CEO, a manager, the assistant or the planner. Nothing applies it but the owner. */
export interface SuggestedHire {
  id: string;
  proposal: HireProposal;
  source: SuggestionSource;
  /** Who proposed it, e.g. "Ada (CEO)". */
  requested_by_name: string;
  /** Why they want the hire. */
  reason: string;
  /** The task the hire is for, if any. */
  task: { id: string; title: string } | null;
  created_at: string;
  status: "pending" | "accepted" | "rejected";
}

export type HireDecision = { decision: "accept"; hire: HireRequest } | { decision: "reject"; reason: string | null };

/**
 * Everything these screens need from the outside world. Passed in as a prop;
 * nothing here calls Tauri. See README.md for the commands behind each method.
 */
export interface HireApi {
  listProfiles(): Promise<JobProfile[]>;
  getProfile(id: string): Promise<JobProfile>;
  /** `clonedFrom` is the source profile id when cloning. */
  createProfile(spec: JobSpec, clonedFrom: string | null): Promise<JobProfile>;
  /** Rejected (conflict) when `version` is no longer current. */
  updateProfile(id: string, version: number, spec: JobSpec): Promise<JobProfile>;
  deleteProfile(id: string, version: number): Promise<void>;
  listEligibleModels(profileId: string, companyId: string, departmentId: string | null): Promise<EligibleModel[]>;
  /** One small real request to this model, so only ever on the person's click; may cost a little. */
  checkTools(companyId: string, model: ModelRef): Promise<ToolCheckRun>;
  hire(request: HireRequest): Promise<HireOutcome>;
  listHireProposals(companyId: string): Promise<SuggestedHire[]>;
  /** Accept runs the hire (with the owner's edits); reject records the decision. */
  decideHireProposal(proposalId: string, decision: HireDecision): Promise<HireOutcome | null>;
}

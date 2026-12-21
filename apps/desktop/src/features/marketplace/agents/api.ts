/**
 * The Agents marketplace (aai-app agents market, backend PR on branch
 * v0.1.2/market-agents). Official agents are the job profiles built into
 * AmericanAI (aai-jobs). Agent packages are third-party skills packages that
 * carry agent profiles: they go through the same fetch, scan and review as
 * skills, and only what the owner granted there reaches a hire.
 *
 * An agent names a model class (its minimum tier), never a model. Which of
 * the user's own connected models fit is asked from the existing staffing
 * rules (`agent_model_fit`).
 */
import { call, type IsoDateTime } from "@/lib/api";
import type { SkillPermissions } from "@/lib/api-extensions";
import type { EligibleModel, JobProfile, JobSpec } from "@/features/hire-from-profile/types";
import type { MarketItem } from "../skills/api";

export interface AgentMeta {
  category: string;
  /** Only ever true for built-ins: a fixed editorial list, never popularity. */
  featured: boolean;
  /** Skill names: built-in Essentials skills, or skills in the same package. */
  recommended_skills: string[];
  never: string | null;
}

export type WithheldReason = "not_granted" | "network" | "not_known";

export interface WithheldTool {
  tool: string;
  reason: WithheldReason;
}

export interface BuiltinAgent {
  /** `builtin:<slug>`, equal to `profile.id`. */
  key: string;
  profile: JobProfile;
  meta: AgentMeta;
  /** Company ids that have it among their hiring options. */
  added_to: string[];
}

export interface PackageAgent {
  /** `package:<package_id>:<path>`. */
  key: string;
  path: string;
  /** `null` when the file could not be read as an agent profile; see `problem`. */
  spec: JobSpec | null;
  meta: AgentMeta;
  problem: string | null;
  /** What a hire from it will not get, and why. */
  tools_withheld: WithheldTool[];
  added_to: string[];
  /** The library profile made when it was first added to a company. */
  profile_id: string | null;
}

export interface AgentPackage {
  market: MarketItem;
  /** What the owner approved in review, when installed. */
  granted: SkillPermissions | null;
  /** Only for an installed, approved and enabled package. */
  profiles: PackageAgent[];
  /** Why its agents could not be read (for example, the package was quarantined). English, from the backend. */
  problem: string | null;
}

export interface AgentMarketplace {
  builtins: BuiltinAgent[];
  packages: AgentPackage[];
}

export type HiringOrigin = { kind: "built_in" } | { kind: "package"; package_id: string; version: string; path: string };

export interface HiringOption {
  company_id: string;
  profile: JobProfile;
  origin: HiringOrigin;
  recommended_skills: string[];
  tools_withheld: WithheldTool[];
  added_at: IsoDateTime;
  /** Why nobody can be hired from it now (package removed, switched off, quarantined or changed). English, from the backend. */
  problem: string | null;
}

/** A connected model and whether an agent of this class may run on it (aai_app::jobs::HireModelOption). */
export type ModelFit = EligibleModel;

export const agentMarketApi = {
  marketplace: () => call<AgentMarketplace>("agent_marketplace"),
  addToCompany: (key: string, companyId: string) => call<HiringOption>("agent_add_to_company", { key, companyId }),
  /** By the agent's key, so it removes whichever version of a package agent the company has. */
  removeFromCompany: (companyId: string, key: string) => call<null>("agent_remove_from_company", { companyId, key }),
  hiringOptions: (companyId: string) => call<HiringOption[]>("company_hiring_options", { companyId }),
  modelFit: (key: string, companyId: string) => call<ModelFit[]>("agent_model_fit", { key, companyId }),
};

/** One file of an exported template: path inside its folder, and text. */
export interface TemplateFile {
  path: string;
  text: string;
}

/** Where in the job a piece was found (aai_bundle::Place). */
export type PiecePlace = "title" | "instructions" | "duties" | "skills";
/** What a piece is (aai_bundle::PieceKind). */
export type PieceKind = "secret" | "path" | "address" | "email" | "id" | "number" | "company" | "person" | "project" | "file_name" | "code";
/** A piece of the employee's own text. `text` is empty for a secret: it is never repeated. */
export interface FoundPiece {
  place: PiecePlace;
  kind: PieceKind;
  text: string;
}

/** What "Share as a template" would save (aai_app::jobs::template). */
export interface EmployeeTemplatePreview {
  title: string;
  summary: string;
  folder_name: string;
  files: TemplateFile[];
  /** Replaced by a notice in the files. */
  removed: FoundPiece[];
  /** Still in the files, although it may be private. */
  kept: FoundPiece[];
  /** What else the files leave out. English, from the backend. */
  notes: string[];
  /** Set when the job uses AmericanAI's own text; the files state it. */
  license: string | null;
}

export const employeeTemplateApi = {
  preview: (employeeId: string) => call<EmployeeTemplatePreview>("employee_template_preview", { employeeId }),
  /** `files` are the previewed ones: the backend refuses when the employee changed since. Returns the new folder's path. */
  save: (employeeId: string, folder: string, files: TemplateFile[]) => call<string>("employee_template_save", { employeeId, folder, files }),
};

/** Under `extensions`, so approving a package in review refreshes the Agents tab too. */
export const agentKeys = {
  marketplace: ["extensions", "agents", "marketplace"] as const,
  modelFit: (key: string, companyId: string) => ["extensions", "agents", "model-fit", key, companyId] as const,
};

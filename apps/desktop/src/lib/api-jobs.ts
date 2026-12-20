/**
 * Job profiles, hiring from them and "describe the job" (src-tauri
 * commands/jobs.rs; aai-jobs, aai-app jobs). Same mirroring rules as `api.ts`;
 * the shapes of the hire screens are in features/hire-from-profile/types.ts.
 */
import type { EligibleModel, HireApi, HireDecision, HireOutcome, HireRequest, JobProfile, JobSpec, ModelRef, SuggestedHire, ToolCheckRun } from "@/features/hire-from-profile/types";
import { call, type CompanyId } from "./api";

/** `aai_jobs::describe::DraftBasis`. */
export type DraftBasis =
  /** The closest job in the library; no model was used. */
  | { kind: "template"; profile_id: string; title: string }
  /** Nothing fits: a plain helper; no model was used. */
  | { kind: "general" }
  | { kind: "model" };

/** `aai_jobs::describe::JobDraft`: nothing in it is saved or allowed yet. */
export interface JobDraft {
  spec: JobSpec;
  basis: DraftBasis;
  /** Tools the model asked for that do not exist here. */
  unknown_tools: string[];
}

/** `AiSkip`: why the picked model did not write the draft. */
export type AiSkip = "emergency_stop" | "paused" | "not_ready" | "spending_limit" | "no_boss" | "failed" | "unusable";

/** `AiPart`. */
export type AiPart = { status: "not_asked" } | { status: "wrote"; model: string } | { status: "not_used"; why: AiSkip; detail: string | null; request_sent: boolean };

/** `DraftedJob`. */
export interface DraftedJob {
  draft: JobDraft;
  ai: AiPart;
}

/** `DraftRequest`. Without `model` nothing leaves this computer. */
export interface DraftRequest {
  description: string;
  company_id: CompanyId | null;
  model: ModelRef | null;
}

/** The hire screens' adapter. One object, so they do not reload. */
export const hireApi: HireApi = {
  listProfiles: () => call<JobProfile[]>("job_profiles_list"),
  getProfile: (id: string) => call<JobProfile>("job_profile_get", { id }),
  createProfile: (spec: JobSpec, clonedFrom: string | null) =>
    clonedFrom === null ? call<JobProfile>("job_profile_create", { spec }) : call<JobProfile>("job_profile_clone", { sourceId: clonedFrom, spec }),
  updateProfile: (id: string, version: number, spec: JobSpec) => call<JobProfile>("job_profile_update", { id, version, spec }),
  deleteProfile: (id: string, version: number) => call<void>("job_profile_delete", { id, version }),
  listEligibleModels: (profileId: string, companyId: string, departmentId: string | null) => call<EligibleModel[]>("job_hire_models", { profileId, companyId, departmentId }),
  checkTools: (companyId: string, model: ModelRef) => call<ToolCheckRun>("job_check_tools", { request: { company_id: companyId, model } }),
  hire: (request: HireRequest) => call<HireOutcome>("job_hire_confirm", { request }),
  listHireProposals: (companyId: string) => call<SuggestedHire[]>("job_hire_proposals_list", { companyId }),
  decideHireProposal: (id: string, decision: HireDecision) => call<HireOutcome | null>("job_hire_proposal_decide", { id, decision }),
};

/** A job draft from a description. Saves nothing and hires nobody. */
export const draftJob = (request: DraftRequest) => call<DraftedJob>("job_draft", { request });

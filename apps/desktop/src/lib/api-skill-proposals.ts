/**
 * Skills learned from work (aai-skills proposals; src-tauri
 * commands/skill_proposals.rs). A proposal's SKILL.md is untrusted text until
 * the owner approves it; approving installs it as a package. Same mirroring
 * rules as `api.ts`.
 */
import { call, type IsoDateTime, type RunId } from "./api";
import type { SkillFinding, SkillPermissions } from "./api-extensions";

/** `ProposalState`. */
export type ProposalState = "pending" | "approving" | "approved" | "rejected";

/** `SkillProposal`. */
export interface SkillProposal {
  id: string;
  state: ProposalState;
  revision: number;
  company_id: string;
  employee_id: string;
  task_id: string;
  source_ref: string;
  skill_name: string;
  skill_md: string;
  ceiling: SkillPermissions;
  findings: SkillFinding[];
  proposed_by: string;
  decided_by: string | null;
  decided_at: IsoDateTime | null;
  decision_note: string | null;
  package_id: string | null;
  version: string | null;
  last_error: string | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/** `ProposeResult`: `created` is false when this run was already proposed. */
export interface ProposeResult {
  proposal: SkillProposal;
  created: boolean;
}

/** `ProposalInstalled`, the part the screens use. */
export interface ProposalInstalled {
  proposal: SkillProposal;
}

/** True when the scan found something the owner must acknowledge before approving. */
export function needsAcknowledgement(p: SkillProposal): boolean {
  return p.findings.some((f) => f.severity === "high" || f.severity === "critical");
}

export const skillProposalsApi = {
  list: (filter: ProposalState | null) => call<SkillProposal[]>("skill_proposals_list", { filter }),
  /** Scopes empty: the skill goes to the source company. */
  approve: (p: SkillProposal, acknowledgeFindings: boolean) =>
    call<ProposalInstalled>("skill_proposal_approve", { id: p.id, approval: { revision: p.revision, skill_md: null, scopes: [], acknowledge_findings: acknowledgeFindings } }),
  reject: (id: string, reason: string) => call<SkillProposal>("skill_proposal_reject", { id, reason }),
  saveRun: (runId: RunId, suggestedName: string) => call<ProposeResult>("skill_save_run", { runId, suggestedName }),
};

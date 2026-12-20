/**
 * The assistant's questions back to the owner (clarifications) and its
 * chief-of-staff proposals (crate `aai-assistant`: routing.rs, staff/mod.rs,
 * staff/review.rs; commands in src-tauri `commands/assistant.rs`). Field names
 * are the Rust field names, enums are serde `snake_case`.
 *
 * Proposals never apply themselves: accepting one carries it out through the
 * app's own authorised calls as the signed-in person, and the outcome
 * (`apply_result`, `apply_note`) is recorded on the proposal, failures too.
 * A `reason` with `reason_source: "model"` is untrusted text: show it as plain
 * text, labelled as the assistant's reasoning.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type Uuid } from "./api";
import type { AssistantConversationId, AssistantMessage, AssistantMessageId, Delegate, DelegationId } from "./api-assistant";

export type ClarificationId = Uuid;
export type StaffProposalId = Uuid;

/** `ReasonSource`: who wrote a reason. `model` reasons are untrusted. */
export type ReasonSource = "model" | "owner" | "system";

/** `ClarificationTopic`. */
export type ClarificationTopic = "which_company" | "what_is_wanted";

/** `ClarificationStatus`. */
export type ClarificationStatus = "awaiting" | "answered" | "resolved" | "dismissed";

/** `CompanyChoice`. */
export interface CompanyChoice {
  id: CompanyId;
  name: string;
}

/** `Clarification`: a question asked of the owner instead of guessing. */
export interface Clarification {
  id: ClarificationId;
  conversation_id: AssistantConversationId;
  request_message_id: AssistantMessageId | null;
  message_id: AssistantMessageId | null;
  topic: ClarificationTopic;
  question: string;
  candidates: CompanyChoice[];
  suggested_company_id: CompanyId | null;
  /** The model's reason for its suggestion: untrusted text. */
  reason: string | null;
  /** The kept request, sent to whichever company the owner picks. */
  pending_action: Delegate | null;
  status: ClarificationStatus;
  answer_message_id: AssistantMessageId | null;
  delegation_id: DelegationId | null;
  created_at: IsoDateTime;
  resolved_at: IsoDateTime | null;
}

/** `Clarification::can_pick_company`. */
export function canPickCompany(c: Clarification): boolean {
  return c.status === "awaiting" && c.pending_action !== null;
}

/** `RoleKind` (aai-org). */
export type RoleKind = "ceo" | "director" | "manager" | "specialist";

/** `StaffAction` (`#[serde(tag = "type")]`). */
export type StaffAction =
  | { type: "hire_employee"; company_id: CompanyId; name: string; title: string; role_kind: RoleKind; description: string; manager_id: EmployeeId | null }
  | { type: "change_instructions"; company_id: CompanyId; employee_id: EmployeeId; employee_name: string; current_description: string; new_description: string }
  | { type: "add_automation"; company_id: CompanyId; employee_id: EmployeeId | null; name: string; schedule: string; task_title: string; task_description: string }
  | { type: "raise_budget"; company_id: CompanyId; current_monthly_usd: number | null; new_monthly_usd: number }
  /** A follow-up task an employee suggested; see `api-suggested-work.ts`. */
  | { type: "add_task"; company_id: CompanyId; employee_id: EmployeeId; employee_name: string; after_task_id: Uuid; after_task_title: string; title: string; description: string };

export type StaffProposalKind = StaffAction["type"];
export type StaffProposalStatus = "pending" | "accepted" | "rejected" | "expired";
export type StaffDrafter = "assistant" | "owner" | "system" | "employee";
export type ApplyResult = "applied" | "failed";

/** `StaffProposal`. */
export interface StaffProposal {
  id: StaffProposalId;
  company_id: CompanyId;
  kind: StaffProposalKind;
  /** One line written by code from the validated action. */
  summary: string;
  action: StaffAction;
  /** Untrusted when `reason_source` is `model`. */
  reason: string;
  reason_source: ReasonSource;
  drafted_by: StaffDrafter;
  status: StaffProposalStatus;
  created_at: IsoDateTime;
  expires_at: IsoDateTime;
  decided_at: IsoDateTime | null;
  decided_by_user: string | null;
  decision_note: string | null;
  applied_at: IsoDateTime | null;
  apply_result: ApplyResult | null;
  apply_note: string | null;
}

/** `StaffFilter`. `limit` 0 means 100. */
export interface StaffFilter {
  status: StaffProposalStatus | null;
  company: CompanyId | null;
  limit: number;
}

/** `StaffReview`: what one review of a company drafted, and what it did not. */
export interface StaffReview {
  company_id: CompanyId;
  drafted: StaffProposal[];
  /** Calls not turned into proposals, and why, in plain language. */
  skipped: string[];
  model_id: string;
}

/** What the owner chose in the accept dialog. */
export interface AcceptChoices {
  note?: string | null;
  /** For an automation: switch it on at once (otherwise it is created off). */
  enableAutomation?: boolean;
}

function ownerTimezone(): string | null {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || null;
  } catch {
    return null;
  }
}

export const assistantStaffApi = {
  /** All conversations' clarifications, oldest first; `awaitingOnly` keeps those still open. */
  clarifications: (awaitingOnly = true) => call<Clarification[]>("assistant_clarifications", { awaitingOnly }),
  /** Send the kept request to `companyId`; returns the messages it posted. */
  chooseCompany: (id: ClarificationId, companyId: CompanyId) => call<AssistantMessage[]>("assistant_choose_company", { id, companyId }),
  dismissClarification: (id: ClarificationId) => call<null>("assistant_dismiss_clarification", { id }),
  /** Newest first. */
  staffProposals: (filter: Partial<StaffFilter> = {}) =>
    call<StaffProposal[]>("assistant_staff_proposals", { filter: { status: null, company: null, limit: 0, ...filter } }),
  /** Accept and carry out; the returned proposal carries the recorded outcome. */
  acceptStaffProposal: (id: StaffProposalId, choices: AcceptChoices = {}) =>
    call<StaffProposal>("assistant_accept_staff_proposal", {
      id,
      note: choices.note ?? null,
      enableAutomation: choices.enableAutomation ?? false,
      timezone: ownerTimezone(),
    }),
  rejectStaffProposal: (id: StaffProposalId, note: string | null = null) => call<StaffProposal>("assistant_reject_staff_proposal", { id, note }),
  /** One model call over the company's records; drafts at most a few proposals. */
  reviewCompany: (companyId: CompanyId) => call<StaffReview>("assistant_review_company", { companyId }),
};

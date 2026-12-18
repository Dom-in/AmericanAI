/**
 * The main assistant (crate `aai-assistant`: model.rs, action.rs, service.rs;
 * commands in src-tauri `commands/assistant.rs`). Same mirroring
 * rules as `api.ts`: field names are the Rust field names, enums are serde
 * `snake_case`.
 *
 * The main assistant is the one conversation the owner talks to. It delegates
 * work to companies (a task, a question or a planning objective), confirms
 * what it sent where, and posts a report when delegated work finishes, fails,
 * needs the owner or has a plan ready. With "Pause automatic" on it only
 * proposes; the owner confirms or dismisses each proposal.
 *
 * If a build lacks these commands every call rejects with Tauri's
 * "Command assistant_… not found" (or "… not allowed by ACL"); the screen
 * recognises that with `isAssistantUnavailable` (lib/assistant.ts) and says so.
 */
import { call, type CompanyId, type IsoDateTime, type TaskId, type Uuid } from "./api";
import type { PlanSessionId } from "./api-planning";

export type AssistantConversationId = Uuid;
export type AssistantMessageId = Uuid;
export type DelegationId = Uuid;
export type ProposalId = Uuid;

/** `Role`. */
export type AssistantRole = "owner" | "assistant";

/** `MessageKind`: what a message is, so the UI can present it. */
export type AssistantMessageKind =
  /** The owner's own words. */
  | "owner"
  /** "Sent to <company>: …": a delegation was made. */
  | "confirmation"
  /** Delegated work finished, failed, needs the owner, or a plan is ready. */
  | "report"
  /** An answer about the state of things, built from the records. */
  | "answer"
  /** A question back to the owner. */
  | "clarify"
  /** Delegations proposed for the owner to confirm. */
  | "proposal"
  /** Something the assistant will not do. */
  | "refusal"
  /** Rate limits, model unavailable and other notices. */
  | "notice";

/** `DelegationKind`: how the request reached the company. */
export type DelegationKind = "task" | "question" | "planning";

/** `DelegationOutcome`: how a delegation ended, once the assistant stopped following it. */
export type DelegationOutcome =
  /** The task was completed (or the question answered). */
  | "completed"
  /** It cannot go on: planning never started or is no longer available. */
  | "failed"
  /** The task was cancelled. */
  | "cancelled"
  /** The owner rejected the plan. */
  | "rejected"
  /** The plan was approved and its project and tasks created. */
  | "applied"
  /** The task or planning session no longer exists. */
  | "removed";

/** `ProposalReason`. */
export type ProposalReason = "paused" | "split" | "rate_limit";

/** `ProposalStatus`. */
export type ProposalStatus = "open" | "confirmed" | "dismissed";

/** `LinkKind`. */
export type LinkKind = "task" | "project" | "plan_session" | "company" | "proposal" | "file" | "commit" | "pull_request" | "url" | "run";

/** `Link`: something a message refers to, for the UI to open. */
export interface AssistantLink {
  kind: LinkKind;
  /** An id for app records, the reference itself for task links (file, URL, commit…). */
  id: string;
  label: string;
}

/** `Conversation`. */
export interface AssistantConversation {
  id: AssistantConversationId;
  title: string;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

/** `AssistantMessage`. */
export interface AssistantMessage {
  id: AssistantMessageId;
  conversation_id: AssistantConversationId;
  role: AssistantRole;
  kind: AssistantMessageKind | (string & {});
  /** Plain text / Markdown. */
  body: string;
  links: AssistantLink[];
  /** The company the message is about, if one. */
  company_id: CompanyId | null;
  delegation_id: DelegationId | null;
  proposal_id: ProposalId | null;
  created_at: IsoDateTime;
}

/** `Delegation`: a piece of work the assistant sent to a company and follows. */
export interface Delegation {
  id: DelegationId;
  conversation_id: AssistantConversationId;
  request_message_id: AssistantMessageId | null;
  kind: DelegationKind;
  company_id: CompanyId;
  /** Task title, the question, or the planning objective. */
  title: string;
  detail: string;
  task_id: TaskId | null;
  plan_session_id: PlanSessionId | null;
  last_reported: string | null;
  /** How it ended, once closed. */
  outcome: DelegationOutcome | null;
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
  /** Set when the assistant stopped following it. */
  closed_at: IsoDateTime | null;
}

/** `DelegationView`: the `Delegation` (flattened) plus where the work stands. */
export interface DelegationView extends Delegation {
  company_name: string;
  /**
   * The status word of the record it follows: the task's `TaskStatus`, or the
   * planning session's `SessionStatus`; `null` while planning is starting or when the record is gone.
   */
  status: string | null;
  /** Plain-language state, as in the Today panel ("waiting for your OK", "Ada is on it"); may be empty. */
  status_detail: string;
}

/** action.rs `Delegate`: one validated request for one existing company. */
export interface Delegate {
  kind: DelegationKind;
  company: CompanyId;
  company_name: string;
  title: string;
  detail: string;
  acceptance_criteria: string[];
}

/** `Proposal`: delegations the assistant only proposed, waiting for the owner. */
export interface Proposal {
  id: ProposalId;
  conversation_id: AssistantConversationId;
  request_message_id: AssistantMessageId | null;
  actions: Delegate[];
  reason: ProposalReason;
  status: ProposalStatus;
  created_at: IsoDateTime;
  decided_at: IsoDateTime | null;
}

/** action.rs `StateQuery`. */
export type StateQuery = "work_in_progress" | "needs_owner" | "done_today" | "delegations" | "companies";

/** `TurnAction` (`#[serde(tag = "type")]`). */
export type TurnAction =
  | { type: "delegated"; delegation: DelegationId }
  | { type: "proposed"; proposal: ProposalId; reason: ProposalReason }
  | { type: "answered"; query: StateQuery }
  | { type: "clarified" }
  | { type: "refused" }
  | { type: "failed" };

/** `TurnOutcome`: what one owner message led to. */
export interface TurnOutcome {
  owner_message: AssistantMessage;
  replies: AssistantMessage[];
  action: TurnAction;
  model_id: string | null;
}

/** aai-app `assistant::AssistantThread`: the main conversation, its recent messages and the switch. */
export interface AssistantThread {
  /** `Assistant::main_conversation()` (created on first use). */
  conversation: AssistantConversation;
  /** `Assistant::messages(conversation, limit)`, oldest first. */
  messages: AssistantMessage[];
  /** `Assistant::paused()`. */
  paused: boolean;
}

/** Webview event carrying each new `AssistantMessage` (`Assistant::subscribe()`), so reports appear live. */
export const ASSISTANT_MESSAGE_EVENT = "aai://assistant-message";

export const assistantApi = {
  /** The main conversation with its newest `limit` messages (1..=1000, default 200). */
  thread: (limit = 200) => call<AssistantThread>("assistant_conversation", { limit }),
  /** Delegations, oldest first; `openOnly` keeps those still followed. */
  delegations: (openOnly = false) => call<DelegationView[]>("assistant_delegations", { openOnly }),
  /** Proposals, oldest first: every one with its decision (`openOnly: false`), or only those waiting. */
  proposals: (openOnly = false) => call<Proposal[]>("assistant_proposals", { openOnly }),
  /** One owner message; resolves after the assistant replied (and delegated or proposed). */
  send: (conversationId: AssistantConversationId, text: string) => call<TurnOutcome>("assistant_send", { conversationId, text }),
  /** Switch "Pause automatic"; returns the switch as stored. */
  setPause: (paused: boolean) => call<boolean>("assistant_set_pause", { paused }),
  /** Carry out a proposal; returns the messages it posted. */
  confirmProposal: (id: ProposalId) => call<AssistantMessage[]>("assistant_confirm_proposal", { id }),
  dismissProposal: (id: ProposalId) => call<null>("assistant_dismiss_proposal", { id }),
  /** The Today panel: what needs the owner, what runs, what got done today. */
  today: () => call<Today>("assistant_today"),
};

/** `TodayItem`. */
export interface TodayItem {
  /** `task`, `plan_session` or `proposal`. */
  kind: LinkKind;
  id: string;
  company_id: CompanyId | null;
  company_name: string;
  title: string;
  /** Plain-language state: "waiting for your OK", "failed: …", "Ada is on it". */
  detail: string;
  /** The record's status word (`in_progress`, `awaiting_approval`, …). */
  status: string;
}

/** `Today`. */
export interface Today {
  needs_you: TodayItem[];
  in_progress: TodayItem[];
  done_today: TodayItem[];
}

/** Every command this module calls (checked against `commands.list` by a src-tauri test). */
export const ASSISTANT_COMMANDS = [
  "assistant_conversation",
  "assistant_delegations",
  "assistant_proposals",
  "assistant_send",
  "assistant_set_pause",
  "assistant_confirm_proposal",
  "assistant_dismiss_proposal",
  "assistant_today",
  "assistant_delegation_history",
  "assistant_clarifications",
  "assistant_choose_company",
  "assistant_dismiss_clarification",
  "assistant_review_company",
  "assistant_staff_proposals",
  "assistant_accept_staff_proposal",
  "assistant_reject_staff_proposal",
] as const;

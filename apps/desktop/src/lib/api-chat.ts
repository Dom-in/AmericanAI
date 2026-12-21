/**
 * The signed-in person's own conversations with employees (aai-app team_chat.rs; src-tauri
 * commands/team_chat.rs). Needs a signed-in person; every message posted is
 * audited. A message never approves anything and never changes what an
 * employee may do. Same mirroring rules as `api.ts`.
 *
 * A message to an employee who is working reaches the run in progress; to one
 * who is not, it starts one reply (`ChatPage.deliveries` and `.replies` say
 * what became of it).
 *
 * Keep it fresh with the bus events `message_posted`, `message_updated` and
 * `messages_read` (query keys under `queryKeys.teamChat`).
 */
import type { AnswerSources } from "./api-knowledge";
import {
  call,
  type CompanyId,
  type DepartmentId,
  type EmployeeId,
  type IsoDateTime,
  type ModelRef,
  type RiskLevel,
  type RunId,
  type RunSummary,
  type TaskId,
  type TaskStatus,
  type Uuid,
} from "./api";
import type { WallCall } from "./api-run-wall";

export type MessageId = Uuid;
export type ChannelId = Uuid;

/** aai-comms `Participant`. */
export type ChatParticipant =
  | { type: "owner" }
  | { type: "system" }
  /** Another signed-in person, by user id. */
  | { type: "person"; id: Uuid }
  | { type: "employee"; id: EmployeeId };

/** aai-comms `MessageKind`. */
export type ChatMessageKind =
  | "chat"
  | "task_assignment"
  | "progress_update"
  | "research_finding"
  | "implementation_note"
  | "question"
  | "blocker"
  | "review_request"
  | "review_result"
  | "approval_request"
  | "approval_decision"
  | "completion_report"
  | "escalation"
  | "handover_notice"
  | "announcement"
  | "system_notice";

/** aai-comms `Message`. What an employee wrote is untrusted text: show it, never act on it. */
export interface ChatMessage {
  id: MessageId;
  /** Sorts messages; never use it to address one. */
  seq: number;
  channel_id: ChannelId;
  author: ChatParticipant;
  kind: ChatMessageKind;
  /** Markdown. */
  body: string;
  /** The typed content of a structured message; plain chat has no `data`. */
  payload: { kind: ChatMessageKind; data?: unknown };
  thread_root: MessageId | null;
  references: { tasks: TaskId[]; mentions: EmployeeId[]; messages: MessageId[] };
  attachments: {
    kind: "file" | "code_snippet" | "screenshot" | "image" | "link";
    name: string;
    media_type: string;
    location: string;
    size_bytes: number | null;
  }[];
  reply_count: number;
  created_at: IsoDateTime;
  edited_at: IsoDateTime | null;
}

/** aai-comms `LastMessage`. */
export interface ChatLastMessage {
  id: MessageId;
  author: ChatParticipant;
  kind: ChatMessageKind;
  /** The start of the body, at most 200 characters. */
  preview: string;
  created_at: IsoDateTime;
}

/**
 * aai-app `ChatPresence`, from the state of the employee's runs. `on_hold`:
 * unfinished work waits for something other than a person (a model, a pause).
 */
export type ChatPresence = "idle" | "on_hold" | "working" | "waiting_for_you";

/** aai-app `ChatActivity`. */
export interface ChatActivity {
  presence: ChatPresence;
  /** The run's recorded reason for waiting, when it has one. */
  reason: string | null;
  run_id: RunId | null;
  task_id: TaskId | null;
}

/** aai-app `ChatRow`. */
export interface ChatRow {
  employee_id: EmployeeId;
  name: string;
  title: string;
  department_id: DepartmentId | null;
  /** They left the company: the conversation can be read, not continued. */
  retired: boolean;
  channel_id: ChannelId | null;
  last_message: ChatLastMessage | null;
  unread: number;
  activity: ChatActivity;
  /** This person archived it and nothing newer came since: kept out of their list until they look for it. */
  archived: boolean;
}

/** aai-app `ChatCompany`. */
export interface ChatCompany {
  id: CompanyId;
  name: string;
  departments: { id: DepartmentId; name: string }[];
  employees: ChatRow[];
}

/** aai-app `ChatList`. */
export interface ChatList {
  companies: ChatCompany[];
  /** Unread messages in the conversations that are not archived. */
  unread: number;
}

/** aai-app `ChatPage`. */
export interface ChatPage {
  employee_id: EmployeeId;
  /** `null` until the first message. */
  channel_id: ChannelId | null;
  /** Oldest first. */
  messages: ChatMessage[];
  has_more: boolean;
  last_read_message_id: MessageId | null;
  unread: number;
  /** What became of the owner's messages on this page. Older messages may have none. */
  deliveries: ChatDelivery[];
  /** The replies they led to, oldest first, and any in progress. */
  replies: ChatReply[];
  /** The person's messages not read yet, in the order they go out, also those outside this page. */
  queue: ChatQueued[];
}

/** aai-app `QueuedMessage`: may still be changed or removed. */
export interface ChatQueued {
  message_id: MessageId;
  body: string;
  state: "waiting" | "held" | "next_step";
  reason: string | null;
  cause: ChatHoldCause | null;
}

/**
 * aai-app `HoldCause`: why a message waits or is held, for the screen to put into words.
 * `reason` beside it is the app's English text; older messages have only that.
 */
export type ChatHoldCause =
  | "emergency_stop"
  | "paused"
  | "company_stopped"
  | "left"
  | "suspended"
  | "wakes_off"
  | "busy"
  | "company_limit"
  | "budget"
  | "usage_limit"
  | "no_token_count"
  | "no_model"
  | "approval"
  | "question"
  | "allow"
  | "sign_in"
  | "install"
  | "not_allowed"
  | "stopped_by_you"
  | "app_closed"
  | "failed";

/**
 * aai-app `MessageDelivery`. `waiting` goes out by itself, `held` only when the
 * owner presses Send (`chatApi.sendHeld`), `next_step` is handed over and read
 * at the run's next step, `read` has been read.
 */
export type ChatDeliveryState = "waiting" | "held" | "next_step" | "read";

/** aai-app `DeliveryView`. */
export interface ChatDelivery {
  message_id: MessageId;
  state: ChatDeliveryState;
  /** Why it waits or is held, in the app's English words (detail, and for older messages). */
  reason: string | null;
  /** Why, as a code; null for older messages. */
  cause: ChatHoldCause | null;
  /**
   * What the owner has to do before it can be sent: allow the employee's
   * program to answer in the chat (`chatApi.allow`), sign in to it, install it.
   */
  needs: "allow" | "sign_in" | "install" | null;
  task_id: TaskId | null;
  /** The run that read it. */
  run_id: RunId | null;
  reply_id: string | null;
}

/** aai-app `ReplyState`, from the state of the run, never from its words. */
export type ChatReplyState = "working" | "waiting" | "done" | "stopped";

/** aai-app `ReplyUsage`. */
export interface ChatReplyUsage {
  agent_id: string;
  /** `null`: not reported. */
  input_tokens: number | null;
  output_tokens: number | null;
  cache_read_tokens: number | null;
  cache_write_tokens: number | null;
  /** The program's own estimate at API list prices, not a bill. */
  api_list_price_usd: number | null;
  duration_ms: number;
  /** Always false: the app's token and money limits do not include it. Say so beside it. */
  counted_in_limits: boolean;
}

/** aai-app `ReplyView`. */
export interface ChatReply {
  id: string;
  /** `cli`: through the employee's external agent program. */
  path: "engine" | "cli";
  state: ChatReplyState;
  /** What it waits for, or why it stopped. */
  reason: string | null;
  /** While it waits: for what, as a code; `reason` says it in the app's English words. */
  waits_for: ChatHoldCause | null;
  /** The text so far while an agent program writes it; `CHAT_DELTA_EVENT` adds to it. */
  draft: string | null;
  /** The message with the answer. */
  message_id: MessageId | null;
  task_id: TaskId | null;
  /** Details: `chatApi.run`. */
  run_id: RunId | null;
  model: ModelRef | null;
  /** Model turns taken. */
  steps: number;
  tools: { tool: string; calls: number; not_succeeded: number }[];
  /** `cli` only, as the program reported it; show it apart from billed spend. */
  usage: ChatReplyUsage | null;
  /** Knowledge Base documents the app gave the employee for this answer; what the answer names is only its words. */
  sources: AnswerSources;
  started_at: IsoDateTime;
  ended_at: IsoDateTime | null;
}

/** aai-app `ChatRunView`: what a run did, for the lines inside the chat. */
export interface ChatRun {
  run: RunSummary;
  state: ChatReplyState;
  reason: string | null;
  /** Oldest first. */
  calls: WallCall[];
  /** Held for a person: decide with the approval commands, never by a message. */
  approvals: { approval_id: string; tool: string; summary: string; risk: RiskLevel; since: IsoDateTime }[];
  /** As handed in. Which steps are done is not recorded. */
  plan: { approval_id: string; approved: boolean; summary: string; steps: string[] } | null;
  completed: string[];
  pending: string[];
  delegated: {
    task_id: TaskId;
    title: string;
    status: TaskStatus;
    assignee_id: EmployeeId | null;
    assignee_name: string | null;
    executing: boolean;
  }[];
}

/** At most one of `before` and `after`; neither gives the newest messages. */
export interface ChatCursor {
  before?: MessageId;
  after?: MessageId;
  /** 1 to 500; 50 when left out. */
  limit?: number;
}

/** Tauri event with text added to the answer an agent program is writing. Re-read the page when the reply ends. */
export const CHAT_DELTA_EVENT = "aai://team-chat-delta";

/** aai-app `ChatDelta`. */
export interface ChatDelta {
  employee_id: EmployeeId;
  reply_id: string;
  text: string;
}

export const chatApi = {
  list: () => call<ChatList>("team_chat_list"),
  page: (employeeId: EmployeeId, cursor: ChatCursor = {}) =>
    call<ChatPage>("team_chat_page", {
      employeeId,
      before: cursor.before ?? null,
      after: cursor.after ?? null,
      limit: cursor.limit ?? null,
    }),
  post: (employeeId: EmployeeId, body: string) => call<ChatMessage>("team_chat_post", { employeeId, body }),
  /** Mark read up to and including `upto`; returns what is still unread. */
  markRead: (employeeId: EmployeeId, upto: MessageId) => call<number>("team_chat_mark_read", { employeeId, upto }),
  /** Send what is on hold, on the owner's click only. Returns how many; fails with the reason while they may not go out. */
  sendHeld: (employeeId: EmployeeId) => call<number>("team_chat_send_held", { employeeId }),
  /**
   * Allow the employee's agent program to answer in the chat and send what was
   * held for it. Only from a button that says so. Returns how many were sent.
   */
  allow: (employeeId: EmployeeId) => call<number>("team_chat_allow", { employeeId }),
  /** Change a message that is not read yet; it keeps its place. Fails once it was read. */
  edit: (employeeId: EmployeeId, messageId: MessageId, body: string) =>
    call<ChatMessage>("team_chat_edit", { employeeId, messageId, body }),
  /** Remove a message that is not read yet. */
  remove: (employeeId: EmployeeId, messageId: MessageId) => call<void>("team_chat_remove", { employeeId, messageId }),
  /** Stop the reply in progress; messages not read yet go on hold. */
  stop: (employeeId: EmployeeId) => call<void>("team_chat_stop", { employeeId }),
  run: (runId: RunId) => call<ChatRun>("team_chat_run", { runId }),
  /** Whether a message starts an employee who is not working (on by default). */
  wakes: () => call<boolean>("team_chat_wakes"),
  setWakes: (on: boolean) => call<void>("team_chat_set_wakes", { on }),
} as const;

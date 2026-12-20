/**
 * The signed-in person's own conversations with employees (aai-app team_chat.rs; src-tauri
 * commands/team_chat.rs). Needs a signed-in person; every message posted is
 * audited. A message never approves anything and never changes what an
 * employee may do. Same mirroring rules as `api.ts`.
 *
 * Keep it fresh with the bus events `message_posted`, `message_updated` and
 * `messages_read` (query keys under `queryKeys.teamChat`).
 */
import { call, type CompanyId, type DepartmentId, type EmployeeId, type IsoDateTime, type RunId, type TaskId, type Uuid } from "./api";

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
}

/** At most one of `before` and `after`; neither gives the newest messages. */
export interface ChatCursor {
  before?: MessageId;
  after?: MessageId;
  /** 1 to 500; 50 when left out. */
  limit?: number;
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
} as const;

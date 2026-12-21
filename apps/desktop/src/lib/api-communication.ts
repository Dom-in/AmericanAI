/**
 * Channels, announcements and the record of what was written (aai-app team_chat/record.rs and
 * channels.rs; src-tauri commands/communication.rs). Needs a signed-in person; role and company
 * are checked in the backend. Writing here starts no work: members read it when they work next.
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type TaskId } from "./api";
import type { ChannelId, ChatLastMessage, ChatMessage, ChatParticipant, MessageId } from "./api-chat";

/** Tauri event without content: something was written or a channel changed. */
export const COMMUNICATION_CHANGED = "aai://communication-changed";

export type RecordKind = "direct" | "channel" | "announcements" | "task";

/** aai-app `RecordQuery`; what is left out means all. */
export interface RecordQuery {
  company?: CompanyId | null;
  /** Only conversations this employee is in or has written in. */
  employee?: EmployeeId | null;
  kind?: RecordKind | null;
  archived?: boolean;
  limit?: number | null;
}

/** aai-app `RecordPerson`. */
export interface RecordPerson {
  id: EmployeeId;
  name: string;
  title: string;
  retired: boolean;
  /** False when channel messages do not reach them. */
  reads_channels: boolean;
  /** They do not only because they were given nothing: the owner can change that. */
  could_read: boolean;
}

/** aai-app `RecordCompany`. */
export interface RecordCompany {
  id: CompanyId;
  name: string;
  people: RecordPerson[];
}

/** aai-app `RecordConversation`. */
export interface RecordConversation {
  channel_id: ChannelId;
  company_id: CompanyId;
  kind: RecordKind;
  /** Empty for the kinds that have none. */
  name: string;
  topic: string;
  task_id: TaskId | null;
  task_title: string | null;
  members: ChatParticipant[];
  last_message: ChatLastMessage | null;
  unread: number;
  archived: boolean;
  /** The person's own conversation with an employee: it goes on in Chat. */
  chat_with: EmployeeId | null;
  can_write: boolean;
  can_edit: boolean;
  created_at: IsoDateTime;
}

export interface RecordList {
  /** Every company the person may see, whatever the filter. */
  companies: RecordCompany[];
  /** Newest message first. */
  conversations: RecordConversation[];
  has_more: boolean;
}

export interface RecordThread {
  conversation: RecordConversation;
  /** Oldest first. */
  messages: ChatMessage[];
  /** In the direction read. */
  has_more: boolean;
}

export interface RecordHits {
  /** Newest first. */
  messages: ChatMessage[];
  /** The conversations they are in. */
  conversations: RecordConversation[];
  has_more: boolean;
}

/** Where to read a conversation from. `up_to`: the page that ends with this message. */
export interface PageAt {
  at: "before" | "after" | "up_to";
  message_id: MessageId;
}

export interface ChannelDraft {
  name: string;
  topic: string;
  members: EmployeeId[];
}

export const communicationApi = {
  list: (query: RecordQuery) => call<RecordList>("communication_list", { query }),
  /** The newest messages when `page` is null. Marks nothing read. */
  page: (channelId: ChannelId, page: PageAt | null) => call<RecordThread>("communication_page", { channelId, page }),
  search: (text: string, query: RecordQuery, before: MessageId | null) => call<RecordHits>("communication_search", { text, query, before }),
  markRead: (channelId: ChannelId, upto: MessageId) => call<void>("communication_mark_read", { channelId, upto }),
  post: (channelId: ChannelId, body: string) => call<ChatMessage>("channel_post", { channelId, body }),
  announce: (companyId: CompanyId, body: string) => call<ChatMessage>("channel_announce", { companyId, body }),
  create: (companyId: CompanyId, draft: ChannelDraft) => call<RecordConversation>("channel_create", { companyId, draft }),
  update: (channelId: ChannelId, draft: ChannelDraft) => call<RecordConversation>("channel_update", { channelId, draft }),
  setArchived: (channelId: ChannelId, archived: boolean) => call<void>("channel_set_archived", { channelId, archived }),
} as const;

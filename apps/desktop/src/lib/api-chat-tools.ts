/**
 * Small tools on the owner's conversations: pin, mark unread, answer a quoted passage
 * (aai-app team_chat/tools.rs; src-tauri commands/chat_tools.rs). Same access rules as
 * `api-chat.ts`; same mirroring rules as `api.ts`.
 */
import { call, type EmployeeId } from "./api";
import type { ChatMessage, MessageId } from "./api-chat";

/** aai-app `ChatQuote`. */
export interface ChatQuote {
  message_id: MessageId;
  /** The passage as selected on screen: at most 2000 characters. */
  text: string;
}

export const chatToolsApi = {
  /** Employees whose conversation this person pinned, first pinned first. */
  pins: () => call<EmployeeId[]>("team_chat_pins"),
  /** Returns the pins as they are afterwards. */
  setPinned: (employeeId: EmployeeId, pinned: boolean) => call<EmployeeId[]>("team_chat_set_pinned", { employeeId, pinned }),
  /** Unread again from this message on, or from their newest one. Returns the unread count. */
  markUnread: (employeeId: EmployeeId, from: MessageId | null = null) => call<number>("team_chat_mark_unread", { employeeId, from }),
  /** A message that quotes a passage of another one in the same conversation. */
  reply: (employeeId: EmployeeId, body: string, quote: ChatQuote) => call<ChatMessage>("team_chat_reply", { employeeId, body, quote }),
} as const;

/**
 * Files attached to a message (aai-app attachments/mod.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type AccountId, type IsoDateTime } from "./api";

export type AttachmentId = string;

/** `Attachment`. `kind` was recognised from the content, not from the name. */
export interface Attachment {
  id: AttachmentId;
  name: string;
  /** "voice": a recorded message, made by the app itself. Played here, never sent to a model. */
  kind: "image" | "text" | "voice";
  media_type: string;
  size_bytes: number;
  created_at: IsoDateTime;
}

/** `Refusal`. */
export type AttachmentRefusal =
  | { reason: "empty" }
  | { reason: "too_large"; limit_bytes: number }
  | { reason: "not_supported" }
  /** Too many files picked and not sent yet, by this person. */
  | { reason: "too_many_waiting"; limit_files: number; limit_bytes: number };

/** `AddedAttachment`. */
export type AddedAttachment = { status: "added"; attachment: Attachment } | { status: "refused"; refusal: AttachmentRefusal };

/** `AttachmentContent`: `data` is base64, `null` when the file is gone from the disk. */
export interface AttachmentContent {
  attachment: Attachment;
  data: string | null;
}

/** `MessageAttachment`. */
export interface MessageAttachment {
  message_id: string;
  attachment: Attachment;
}

/** `AttachmentCheck`: what happens if these files are sent now. */
export interface AttachmentCheck {
  provider: string;
  account_name: string;
  model_id: string;
  on_this_computer: boolean;
  sees_pictures: "yes" | "no" | "unknown";
  blocked: boolean;
  may_hold_secrets: AttachmentId[];
  earlier_files: number;
  /** How many of those this account was never sent; 0 when the model runs on this computer. */
  earlier_files_new_here: number;
}

export const attachmentsApi = {
  /** `data` is base64. The file is stored but belongs to nothing until it is sent. */
  add: (name: string, data: string) => call<AddedAttachment>("attachment_add", { name, data }),
  /** Takes back a file that was not sent. */
  remove: (id: AttachmentId) => call<null>("attachment_remove", { id }),
  open: (id: AttachmentId) => call<AttachmentContent>("attachment_open", { id }),
  ofConversation: (conversationId: string) => call<MessageAttachment[]>("conversation_attachments", { conversationId }),
  check: (ids: AttachmentId[], accountId: AccountId, modelId: string, conversationId: string | null) =>
    call<AttachmentCheck>("attachments_check", { ids, accountId, modelId, conversationId }),
} as const;

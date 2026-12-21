/** Rules for attaching files that need no component: what to take, what to say. */
import type { Attachment, AttachmentCheck, AttachmentRefusal } from "./api-attachments";
import { formatBytes } from "./format";
import { plural, t } from "./i18n";

/** Files on one message. Mirrors `MAX_PER_TARGET`; the backend decides. */
export const MAX_FILES = 5;
/**
 * Files above this are not even read into memory. The backend's real limits
 * are lower and depend on what the file turns out to be.
 */
export const READ_LIMIT_BYTES = 10 * 1024 * 1024;

/** What the file dialog offers first. Anything else is still checked by content. */
export const ACCEPT = "image/png,image/jpeg,image/gif,image/webp,text/*,.md,.csv,.json,.log,.yaml,.yml,.toml,.xml";

/** One file on the message being written. */
export interface DraftFile {
  key: string;
  name: string;
  size: number;
  state: "adding" | "ready" | "failed";
  /** Set when `ready`. */
  attachment?: Attachment;
  /** Pictures only: a data: URL. */
  preview?: string;
  /** Set when `failed`. */
  problem?: string;
}

/**
 * The files in a paste. Programs such as Word and Excel put a picture of the
 * copied text next to the text; the text is what people expect then.
 */
export function pastedFiles(data: Pick<DataTransfer, "files" | "getData"> | null): File[] {
  if (!data || data.getData("text/plain") !== "") return [];
  return [...data.files];
}

/** Splits picked files into those that still fit on the message and how many do not. */
export function fitFiles<T>(current: readonly DraftFile[], picked: readonly T[]): { take: T[]; over: number } {
  const room = Math.max(0, MAX_FILES - current.filter((f) => f.state !== "failed").length);
  return { take: picked.slice(0, room), over: Math.max(0, picked.length - room) };
}

export function refusalText(refusal: AttachmentRefusal): string {
  switch (refusal.reason) {
    case "empty":
      return t("attachments.refused.empty");
    case "too_large":
      return t("attachments.refused.tooLarge", { limit: formatBytes(refusal.limit_bytes) });
    case "not_supported":
      return t("attachments.refused.notSupported");
    case "too_many_waiting":
      return t("attachments.refused.tooManyWaiting", { files: refusal.limit_files, size: formatBytes(refusal.limit_bytes) });
  }
}

export interface SendNote {
  tone: "info" | "warn" | "block";
  text: string;
}

/** What to tell the owner before sending, most important first. */
export function sendNotes(files: readonly DraftFile[], check: AttachmentCheck): SendNote[] {
  const notes: SendNote[] = [];
  const ready = files.flatMap((f) => (f.attachment ? [f.attachment] : []));
  if (check.blocked) {
    notes.push({ tone: "block", text: t("attachments.note.cannotSee", { model: check.model_id }) });
  } else if (check.sees_pictures === "unknown" && ready.some((a) => a.kind === "image")) {
    notes.push({ tone: "warn", text: t("attachments.note.maybeCannotSee", { model: check.model_id }) });
  }
  for (const a of ready) {
    if (check.may_hold_secrets.includes(a.id)) notes.push({ tone: "warn", text: t("attachments.note.secret", { name: a.name }) });
  }
  if (check.earlier_files_new_here > 0) {
    notes.push({ tone: "warn", text: plural("attachments.note.earlierNew", check.earlier_files_new_here, { provider: check.provider, account: check.account_name }) });
  }
  if (ready.length === 0) return notes;
  if (check.on_this_computer) {
    notes.push({ tone: "info", text: t("attachments.note.staysHere") });
  } else {
    const earlier = check.earlier_files > 0 && check.earlier_files_new_here === 0 ? " " + plural("attachments.note.earlier", check.earlier_files) : "";
    notes.push({ tone: "info", text: t("attachments.note.goesTo", { provider: check.provider, account: check.account_name }) + earlier });
  }
  return notes;
}

/**
 * Stops the window from opening a file that is dropped outside a place that
 * takes files, which would replace the app. Called once at start: Tauri's own
 * drop handling is off (`dragDropEnabled`) so that pages can receive files.
 */
export function blockStrayFileDrops(target: Pick<Window, "addEventListener"> = window): void {
  const swallow = (e: DragEvent) => {
    if (!e.dataTransfer?.types.includes("Files") || e.defaultPrevented) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = "none";
  };
  target.addEventListener("dragover", swallow);
  target.addEventListener("drop", swallow);
}

/** Base64 of a file's bytes, as the backend takes it. */
export async function fileToBase64(file: Blob): Promise<string> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let binary = "";
  // In pieces: one call with millions of arguments overflows the stack.
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(binary);
}

/** Only for media types the backend recognised as pictures. */
export const pictureUrl = (a: Attachment, base64: string): string => `data:${a.media_type};base64,${base64}`;

/** The text of a stored text file (the backend only takes UTF-8). */
export const base64ToText = (base64: string): string => new TextDecoder().decode(Uint8Array.from(atob(base64), (c) => c.charCodeAt(0)));

import { useQuery } from "@tanstack/react-query";
import { useCallback, useMemo, useRef, useState, type ClipboardEvent, type DragEvent } from "react";
import { toAppError } from "@/lib/api";
import { attachmentsApi, type Attachment, type AttachmentCheck, type AttachmentId } from "@/lib/api-attachments";
import { MAX_FILES, READ_LIMIT_BYTES, fileToBase64, fitFiles, pastedFiles, pictureUrl, refusalText, type DraftFile } from "@/lib/attachments";
import { plural, t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Where the message will go: how to ask the backend, and what the answer depends on. */
export interface AttachmentTargetCheck {
  key: readonly unknown[];
  run: (ids: AttachmentId[]) => Promise<AttachmentCheck>;
}

export interface Attachments {
  files: DraftFile[];
  /** What happens if the message is sent now; `null` until known. */
  check: AttachmentCheck | null;
  checkError: Error | null;
  retryCheck: () => void;
  /** False while files are being stored or checked, and when the model cannot take them. */
  canSend: boolean;
  /** Pass these with the message. */
  ids: AttachmentId[];
  /** Pass this with the message: the owner sees that files already in the chat go to a new account. */
  olderFilesOk: boolean;
  add: (picked: readonly File[]) => void;
  remove: (key: string) => void;
  /** The message is on its way: forget the files, they now belong to it. */
  sent: () => void;
  /** The message could not be sent: its files are still waiting. */
  restore: (files: readonly DraftFile[]) => void;
  dragging: boolean;
  /** Spread on the composer's outer element. */
  dropProps: {
    onDragEnter: (e: DragEvent) => void;
    onDragOver: (e: DragEvent) => void;
    onDragLeave: (e: DragEvent) => void;
    onDrop: (e: DragEvent) => void;
  };
  /** Put on the text field. Pasted text is left alone. */
  onPaste: (e: ClipboardEvent) => void;
}

const hasFiles = (e: DragEvent) => e.dataTransfer.types.includes("Files");

/**
 * The files on a message that is being written. `target` is `null` until it is
 * known where the message goes; files can be picked already, not sent.
 */
export function useAttachments(target: AttachmentTargetCheck | null): Attachments {
  const [files, setFiles] = useState<DraftFile[]>([]);
  const current = useRef(files);
  current.current = files;
  const [depth, setDepth] = useState(0);

  const change = useCallback((next: (f: DraftFile[]) => DraftFile[]) => {
    current.current = next(current.current);
    setFiles(current.current);
  }, []);

  const add = useCallback(
    (picked: readonly File[]) => {
      if (picked.length === 0) return;
      const { take, over } = fitFiles(current.current, picked);
      if (over > 0) toast("error", plural("attachments.tooMany", over), t("attachments.atMost", { max: MAX_FILES }));
      const drafts = take.map((file) => ({ file, key: crypto.randomUUID() }));
      change((f) => [...f, ...drafts.map(({ file, key }): DraftFile => ({ key, name: file.name, size: file.size, state: "adding" }))]);
      for (const { file, key } of drafts) {
        void store(file).then((result) => {
          const stillThere = current.current.some((f) => f.key === key);
          if (stillThere) change((f) => f.map((d) => (d.key === key ? { ...d, ...result } : d)));
          else if (result.attachment) discard(result.attachment.id);
        });
      }
    },
    [change],
  );

  const remove = useCallback(
    (key: string) => {
      const file = current.current.find((f) => f.key === key);
      change((f) => f.filter((d) => d.key !== key));
      if (file?.attachment) discard(file.attachment.id);
    },
    [change],
  );

  const sent = useCallback(() => change(() => []), [change]);
  const restore = useCallback((back: readonly DraftFile[]) => change((f) => [...back, ...f]), [change]);

  const ids = files.flatMap((f) => (f.attachment ? [f.attachment.id] : []));
  const check = useQuery({
    queryKey: ["attachments", "check", ...(target?.key ?? []), ids],
    queryFn: () => (target as AttachmentTargetCheck).run(ids),
    // Without new files too: switching the model may send earlier ones to a new account.
    enabled: target !== null,
    // Depends on the model list and the conversation, which change elsewhere.
    staleTime: 0,
  });
  const answer = check.data ?? null;
  const adding = files.some((f) => f.state === "adding");

  return {
    files,
    check: answer,
    checkError: ids.length > 0 ? check.error : null,
    retryCheck: () => void check.refetch(),
    // Without new files a failed check does not stop the chat: the backend refuses on its own.
    canSend: !adding && (answer ? !answer.blocked : target === null || (ids.length === 0 && check.isError)),
    ids,
    olderFilesOk: (answer?.earlier_files_new_here ?? 0) > 0,
    add,
    remove,
    sent,
    restore,
    dragging: depth > 0,
    dropProps: {
      // Enter and leave also fire for children, hence the count.
      onDragEnter: (e) => {
        if (hasFiles(e)) setDepth((d) => d + 1);
      },
      onDragOver: (e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
      },
      onDragLeave: (e) => {
        if (hasFiles(e)) setDepth((d) => Math.max(0, d - 1));
      },
      onDrop: (e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        setDepth(0);
        add([...e.dataTransfer.files]);
      },
    },
    onPaste: (e) => {
      const pasted = pastedFiles(e.clipboardData);
      if (pasted.length === 0) return;
      e.preventDefault();
      add(pasted);
    },
  };
}

/** The files on a conversation's messages, by message. */
export function useConversationFiles(conversationId: string): ReadonlyMap<string, Attachment[]> {
  const files = useQuery({ queryKey: ["attachments", "conversation", conversationId], queryFn: () => attachmentsApi.ofConversation(conversationId) });
  return useMemo(() => {
    const byMessage = new Map<string, Attachment[]>();
    for (const f of files.data ?? []) byMessage.set(f.message_id, [...(byMessage.get(f.message_id) ?? []), f.attachment]);
    return byMessage;
  }, [files.data]);
}

async function store(file: File): Promise<Partial<DraftFile>> {
  if (file.size > READ_LIMIT_BYTES) {
    return { state: "failed", problem: t("attachments.refused.farTooLarge") };
  }
  try {
    const data = await fileToBase64(file);
    const added = await attachmentsApi.add(file.name, data);
    if (added.status === "refused") return { state: "failed", problem: refusalText(added.refusal) };
    const a = added.attachment;
    return { state: "ready", name: a.name, attachment: a, preview: a.kind === "image" ? pictureUrl(a, data) : undefined };
  } catch (e) {
    return { state: "failed", problem: toAppError(e).message };
  }
}

/** The file is off the message either way; unsent files are also cleaned up after a day. */
function discard(id: AttachmentId): void {
  attachmentsApi.remove(id).catch((e: unknown) => console.warn("a removed attachment was not deleted yet", e));
}

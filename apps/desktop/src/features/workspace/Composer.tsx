/** The message box under a conversation: send, stop and the model it will use. */
import { ArrowUp, Square } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, type KeyboardEvent } from "react";
import { Button } from "@/components/ui";
import { AttachButton, AttachmentTray } from "@/features/attachments/AttachmentTray";
import type { Attachments } from "@/features/attachments/useAttachments";
import { RecordingDraft } from "@/features/voice/VoicePlayer";
import { recordings, useRecording } from "@/features/voice/recordings";
import { ConversationBar } from "@/features/voice/ConversationBar";
import { useConversing } from "@/features/voice/conversing";
import { RecordButton, TalkButton, TalkLine } from "@/features/voice/TalkButton";
import type { TalkHandle } from "@/features/voice/useTalk";
import { getSendKey, isSendKeyEvent } from "@/app/appearance";
import { useT } from "@/lib/i18n";

// ---- composer -------------------------------------------------------------------

interface ComposerProps {
  conversationId: string;
  draft: string;
  onDraft: (text: string) => void;
  onSend: () => void;
  onStop: () => void;
  generating: boolean;
  stopping: boolean;
  /** Why sending is impossible right now, if it is. */
  blocked: string | null;
  modelLabel: string | null;
  attachments: Attachments;
  /** Speaking instead of typing. */
  speech: TalkHandle;
}

export function Composer({ conversationId, draft, onDraft, onSend, onStop, generating, stopping, blocked, modelLabel, attachments, speech }: ComposerProps) {
  const t = useT();
  const recording = useRecording(conversationId);
  const byVoice = useConversing(conversationId);
  const ref = useRef<HTMLTextAreaElement>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 220)}px`;
  }, [draft]);

  useEffect(() => {
    if (!generating) ref.current?.focus();
  }, [generating]);

  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (isSendKeyEvent(e.nativeEvent, getSendKey())) {
      e.preventDefault();
      onSend();
    }
  };

  return (
    <div className="composer" {...attachments.dropProps}>
      <AttachmentTray attachments={attachments} />
      {byVoice && <ConversationBar conversationId={conversationId} handle={speech} disabled={blocked !== null} />}
      <TalkLine {...speech} />
      {recording && <RecordingDraft recording={recording} onRemove={() => recordings.discard(conversationId)} />}
      <div className="composer-box">
        <AttachButton attachments={attachments} disabled={blocked !== null} />
        <textarea
          ref={ref}
          className="composer-input"
          rows={1}
          value={draft}
          onChange={(e) => onDraft(e.target.value)}
          onKeyDown={onKeyDown}
          onPaste={attachments.onPaste}
          placeholder={blocked ?? t("workspace.composerPlaceholder")}
          aria-label={t("workspace.message")}
          disabled={blocked !== null && !generating}
        />
        {!byVoice && (
          <>
            <RecordButton {...speech} disabled={blocked !== null || recording !== null} />
            <TalkButton {...speech} disabled={blocked !== null} />
          </>
        )}
        {generating ? (
          <Button className="composer-go is-stop" icon={Square} onClick={onStop} busy={stopping} title={t("workspace.stopTitle")}>
            <span className="sr-only">{t("workspace.stop")}</span>
          </Button>
        ) : (
          <Button className="composer-go" variant="primary" icon={ArrowUp} title={t("workspace.send")} onClick={onSend} disabled={blocked !== null || !attachments.canSend || (draft.trim() === "" && attachments.ids.length === 0)}>
            <span className="sr-only">{t("workspace.send")}</span>
          </Button>
        )}
      </div>
      <div className="composer-foot faint">
        {blocked ? <span className="tone-warn">{blocked}</span> : <span className="truncate">{t("workspace.nextReplyFrom", { model: modelLabel ?? "" })}</span>}
        <span>{t("workspace.storedNeutral")}</span>
      </div>
    </div>
  );
}

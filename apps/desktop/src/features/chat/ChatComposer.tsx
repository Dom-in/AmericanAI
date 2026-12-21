/** The message box: one rounded field, the owner's send key, and Stop while the employee works. */
import { ArrowUp, Square } from "lucide-react";
import { useEffect, useLayoutEffect, type KeyboardEvent, type RefObject } from "react";
import { getSendKey, isSendKeyEvent } from "@/app/appearance";
import { Spinner, cx } from "@/components/ui";
import { RecordingDraft } from "@/features/voice/VoicePlayer";
import { recordings, useRecording } from "@/features/voice/recordings";
import { ConversationBar } from "@/features/voice/ConversationBar";
import { useConversing } from "@/features/voice/conversing";
import { RecordButton, TalkButton, TalkLine } from "@/features/voice/TalkButton";
import { joinWords } from "@/features/voice/talk";
import { useTalk } from "@/features/voice/useTalk";
import { useVoiceSettings } from "@/features/voice/data";
import { t, useT } from "@/lib/i18n";

const MAX_HEIGHT = 220;

interface Props {
  /** Whose conversation it is. Voice messages are kept under it; without one there are none. */
  conversationId?: string;
  boxRef: RefObject<HTMLTextAreaElement | null>;
  name: string;
  /** What the empty box says, when it is not "Message {name}". */
  placeholder?: string;
  draft: string;
  onDraft: (text: string) => void;
  onSend: (text: string) => void;
  /** What sending does right now: send, or wait until the employee is free. */
  sendLabel: string;
  /** Why nothing can be written here any more, if so. */
  closed: string | null;
  /** Something the owner should know before writing; sending still works. */
  note: string | null;
  /** Stops the employee's current work; null when there is nothing to stop. */
  onStop: (() => void) | null;
  stopping: boolean;
}

export function ChatComposer({ conversationId = "", boxRef: ref, name, placeholder = t("chat.messageTo", { name }), draft, onDraft, onSend, sendLabel, closed, note, onStop, stopping }: Props) {
  useT();
  const text = draft.trim();

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
  }, [draft, ref]);

  // Opening a conversation puts the cursor in its message box, at the end of any draft.
  useEffect(() => {
    const el = ref.current;
    if (!el || document.querySelector("dialog[open]")) return;
    el.focus({ preventScroll: true });
    el.setSelectionRange(el.value.length, el.value.length);
  }, [ref]);

  const checkFirst = useVoiceSettings().data?.check_before_sending ?? false;
  const recording = useRecording(conversationId);
  const byVoice = useConversing(conversationId);
  const speech = useTalk({
    // Words added to a message that was already begun are never sent by themselves.
    onWords: (words, { send: wanted, recording: made }) => {
      if (made) recordings.set(conversationId, made);
      if (wanted && !recording && !checkFirst && text === "" && !closed) onSend(words);
      else {
        onDraft(joinWords(draft, words));
        ref.current?.focus();
      }
    },
    onLeft: (words, made) => {
      if (made) recordings.set(conversationId, made);
      onDraft(joinWords(draft, words));
    },
  });

  if (closed) return <p className="chat-closed">{closed}</p>;

  const send = () => {
    if (!text) return;
    onDraft("");
    onSend(text);
    ref.current?.focus();
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (isSendKeyEvent(e.nativeEvent, getSendKey())) {
      e.preventDefault();
      send();
    }
  };
  // With text in the box the button sends it; with an empty box it stops the work under way.
  const stops = onStop !== null && text === "";

  return (
    <div className="chat-composer">
      {note && (
        <p className="chat-composer-note" role="status">
          {note}
        </p>
      )}
      {byVoice && <ConversationBar conversationId={conversationId} handle={speech} />}
      <TalkLine {...speech} />
      {recording && <RecordingDraft recording={recording} onRemove={() => recordings.discard(conversationId)} />}
      <div className="chat-box">
        <textarea ref={ref} rows={1} value={draft} placeholder={placeholder} aria-label={placeholder} onChange={(e) => onDraft(e.target.value)} onKeyDown={onKeyDown} />
        {!byVoice && (
          <>
            {conversationId && <RecordButton {...speech} disabled={recording !== null} />}
            <TalkButton {...speech} />
          </>
        )}
        {stops ? (
          <button type="button" className="chat-go is-stop" onClick={onStop} disabled={stopping} aria-label={t("chat.stopPerson", { name })} title={t("chat.stopPerson", { name })}>
            {stopping ? <Spinner label="" /> : <Square size={13} fill="currentColor" aria-hidden />}
          </button>
        ) : (
          <button type="button" className={cx("chat-go", text !== "" && "is-ready")} onClick={send} disabled={text === ""} aria-label={sendLabel} title={sendLabel}>
            <ArrowUp size={18} aria-hidden />
          </button>
        )}
      </div>
    </div>
  );
}

/** Listening to a recorded voice message, before it is sent and in the conversation. */
import { AlertTriangle, Pause, Play, Trash2 } from "lucide-react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useEffect, useReducer, useState, useSyncExternalStore } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { failText } from "@/components/LoadProblem";
import { IconButton } from "@/components/ui";
import type { Attachment } from "@/lib/api-attachments";
import { voiceApi } from "@/lib/api-voice";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { onVoiceEvent } from "./data";
import { Player, lengthMs } from "./player";
import { recordingsChanged } from "./recordings";
import { clock } from "./talk";
import "./voice.css";

const player = new Player({ play: voiceApi.playMessage, stop: voiceApi.speakStop });
let connected = false;
function subscribe(listener: () => void): () => void {
  if (!connected) {
    connected = true;
    onVoiceEvent((e) => player.onEvent(e));
  }
  return player.subscribe(listener);
}
const STEP_MS = 100;

function VoicePlayer({ recording }: { recording: Attachment }) {
  const t = useT();
  const { id } = recording;
  const length = lengthMs(recording.size_bytes);
  const state = useSyncExternalStore(subscribe, player.get, player.get);
  const mine = state.id === id;
  const playing = mine && state.playing;
  const [, tick] = useReducer((n: number) => n + 1, 0);
  useEffect(() => {
    if (!playing) return;
    const timer = setInterval(tick, STEP_MS);
    return () => clearInterval(timer);
  }, [playing]);
  const at = Math.min(length, playing ? player.position(id) : mine ? state.fromMs : 0);
  return (
    <div className="voice-player">
      <IconButton icon={playing ? Pause : Play} size={16} label={t(playing ? "voice.pause" : "voice.play")} onClick={() => (playing ? player.pause() : void player.play(id))} />
      <input type="range" min={0} max={Math.ceil(length)} step={STEP_MS} value={at} aria-label={t("voice.position")} aria-valuetext={clock(at)} onChange={(e) => player.seek(id, Number(e.target.value))} />
      <span className="num">{clock(at > 0 ? at : length)}</span>
      {mine && state.failed && (
        <span role="alert">
          <AlertTriangle size={14} aria-label={t("voice.playFailed")} />
        </span>
      )}
    </div>
  );
}

/** Above the message box: the recording whose words are in the box. */
export function RecordingDraft({ recording, onRemove }: { recording: Attachment; onRemove: () => void }) {
  const t = useT();
  return (
    <div className="voice-line voice-draft">
      <VoicePlayer recording={recording} />
      <span className="voice-line-hint">{t("voice.recordingHint")}</span>
      <IconButton
        icon={Trash2}
        label={t("voice.removeRecording")}
        onClick={() => {
          if (player.get().id === recording.id) player.pause();
          onRemove();
        }}
      />
    </div>
  );
}

/** On a message: the recording, that its text is what went out, and deleting only the sound. */
export function SentRecording({ recording }: { recording: Attachment }) {
  const t = useT();
  const client = useQueryClient();
  const [asking, setAsking] = useState(false);
  const remove = useMutation({
    mutationFn: () => voiceApi.removeRecording(recording.id),
    onError: (e) => toast("error", t("voice.recordingNotRemoved"), failText(e)),
    onSettled: () => {
      setAsking(false);
      return recordingsChanged(client);
    },
  });
  return (
    <div className="voice-sent">
      <div className="voice-sent-row">
        <VoicePlayer recording={recording} />
        <IconButton icon={Trash2} size={14} label={t("voice.removeRecording")} onClick={() => setAsking(true)} />
      </div>
      <p>{t("voice.sentRecording")}</p>
      <ConfirmDialog
        open={asking}
        onClose={() => setAsking(false)}
        onConfirm={() => {
          if (player.get().id === recording.id) player.pause();
          remove.mutate();
        }}
        title={t("voice.removeRecordingTitle")}
        confirmLabel={t("common.delete")}
        danger
        busy={remove.isPending}
      >
        <p>{t("voice.removeRecordingText")}</p>
      </ConfirmDialog>
    </div>
  );
}

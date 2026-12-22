/** The microphone in a message box, and the line above the box while it listens. */
import { AudioLines, Mic, Settings, Square, X } from "lucide-react";
import { useEffect, useRef, useState, type MouseEvent, type PointerEvent } from "react";
import { Button, IconButton, Spinner, cx } from "@/components/ui";
import { hasBackend, toAppError } from "@/lib/api";
import { voiceApi } from "@/lib/api-voice";
import { useT } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { toast } from "@/lib/toast";
import { useVoicePack, useVoiceSettings } from "./data";
import { clock, percent, type Talk } from "./talk";
import { TalkSetup } from "./TalkSetup";
import type { TalkHandle } from "./useTalk";
import "./voice.css";

type Holding = Pick<TalkHandle, "talk" | "state">;

interface Props extends Holding {
  disabled?: boolean;
}

export function TalkButton({ talk, state, disabled = false }: Props) {
  const t = useT();
  const pack = useVoicePack("hearing");
  const [setup, setSetup] = useState(false);
  const held = useRef(false);
  const ready = pack?.state === "ready";

  const press = () => {
    if (ready) talk.press();
    else setSetup(true);
  };
  useTalkKeys(talk, !disabled && !!pack, press);
  if (!hasBackend() || !pack) return null;

  const onPointerDown = (e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0 || !ready) return;
    // The cursor stays in the message box.
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    held.current = true;
    talk.press();
  };
  const letGo = (send: boolean) => {
    if (!held.current) return;
    held.current = false;
    talk.release(send);
  };
  const onClick = (e: MouseEvent) => {
    if (!ready) setSetup(true);
    // Pointer presses were handled above; this is the keyboard or a screen reader.
    else if (e.detail === 0) talk.toggle();
  };
  const on = !state.recording && (state.phase === "listening" || state.phase === "opening");
  const label = pack.state === "downloading" ? t("voice.buttonDownloading", { percent: percent(pack.done, pack.total) }) : t(on && state.latched ? "voice.buttonEnd" : "voice.button");

  return (
    <>
      <button
        type="button"
        className={cx("voice-mic", on && "is-on")}
        disabled={disabled || state.phase === "writing" || state.recording}
        aria-label={label}
        aria-pressed={on}
        title={ready && !on ? t("voice.buttonHint") : label}
        onPointerDown={onPointerDown}
        onPointerUp={() => letGo(true)}
        onPointerCancel={() => letGo(false)}
        onContextMenu={(e) => held.current && e.preventDefault()}
        onClick={onClick}
      >
        <Mic size={18} aria-hidden />
      </button>
      {setup && <TalkSetup pack={pack} onClose={() => setSetup(false)} />}
    </>
  );
}

/** Starts a voice message; its line above the box ends it. */
export function RecordButton({ talk, state, disabled = false }: Props) {
  const t = useT();
  const pack = useVoicePack("hearing");
  const [setup, setSetup] = useState(false);
  if (!hasBackend() || !pack) return null;
  return (
    <>
      <button type="button" className="voice-mic" disabled={disabled || state.phase !== "idle"} aria-label={t("voice.record")} title={t("voice.record")} onClick={() => (pack.state === "ready" ? talk.record() : setSetup(true))}>
        <AudioLines size={18} aria-hidden />
      </button>
      {setup && <TalkSetup pack={pack} use="record" onClose={() => setSetup(false)} />}
    </>
  );
}

/** Shown while the microphone is on, while the words are written down, and when something went wrong. */
export function TalkLine({ talk, state }: Holding) {
  const t = useT();
  const check = useVoiceSettings().data?.check_before_sending ?? false;
  // When this line goes, whatever shows instead of the message box, the microphone closes.
  useEffect(talk.showSign, [talk]);
  if (state.problem)
    return (
      <div className="voice-line is-problem">
        <p>{t(`voice.problem.${state.problem}`)}</p>
        {state.problem === "microphone_refused" && (
          <Button size="sm" icon={Settings} onClick={() => voiceApi.openMicrophoneSettings().catch((e: unknown) => toast("error", errorText(toAppError(e), t)))}>
            {t("voice.openWindowsSettings")}
          </Button>
        )}
        <IconButton icon={X} label={t("common.close")} onClick={() => talk.dismissProblem()} />
      </div>
    );
  if (state.phase === "idle") return null;
  if (state.phase === "writing")
    return (
      <div className="voice-line">
        <Spinner label="" />
        <p>{t("voice.writing")}</p>
        <IconButton icon={X} label={t("voice.forget")} onClick={() => talk.cancel()} />
      </div>
    );
  const end = check ? (state.latched ? "voice.pressToCheck" : "voice.releaseToCheck") : state.latched ? "voice.pressToSend" : "voice.releaseToSend";
  return (
    <div className="voice-line is-on">
      <span className="voice-dot" aria-hidden />
      <strong>{t(state.recording ? "voice.recording" : "voice.listening")}</strong>
      <Meter levels={state.levels} />
      {state.phase === "listening" && <Seconds since={state.since} />}
      {state.recording ? (
        <Button size="sm" className="voice-end" icon={Square} disabled={state.phase !== "listening"} onClick={() => talk.record()}>
          {t("voice.done")}
        </Button>
      ) : (
        <span className="voice-line-hint">{t(end)}</span>
      )}
      <IconButton icon={X} label={t("voice.forget")} onClick={() => talk.cancel()} />
    </div>
  );
}

const BARS = 24;

/** How loud it is, so that a silent microphone shows. */
function Meter({ levels }: { levels: readonly number[] }) {
  return (
    <span className="voice-meter" aria-hidden>
      {Array.from({ length: BARS }, (_, i) => (
        <i key={i} style={{ height: `${Math.max(12, Math.round((levels[levels.length - BARS + i] ?? 0) * 100))}%` }} />
      ))}
    </span>
  );
}

function Seconds({ since }: { since: number }) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(timer);
  }, []);
  return <span className="num faint">{clock(now - since)}</span>;
}

/** Ctrl+Space: the same as the button, from anywhere on the page. Escape forgets what was said. */
function useTalkKeys(talk: Talk, enabled: boolean, onPress: () => void): void {
  const press = useRef(onPress);
  press.current = onPress;
  const held = useRef(false);
  useEffect(() => {
    const free = () => document.querySelector("dialog[open]") === null;
    const onDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && talk.get().phase !== "idle" && free()) {
        // Only this, and not also "stop the reply".
        e.preventDefault();
        e.stopImmediatePropagation();
        talk.cancel();
      } else if (e.key === " " && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
        e.preventDefault();
        if (!enabled || e.repeat || !free()) return;
        held.current = true;
        press.current();
      }
    };
    const onUp = (e: KeyboardEvent) => {
      if (!held.current || (e.key !== " " && e.key !== "Control")) return;
      held.current = false;
      talk.release();
    };
    window.addEventListener("keydown", onDown, true);
    window.addEventListener("keyup", onUp, true);
    return () => {
      window.removeEventListener("keydown", onDown, true);
      window.removeEventListener("keyup", onUp, true);
    };
  }, [talk, enabled]);
}

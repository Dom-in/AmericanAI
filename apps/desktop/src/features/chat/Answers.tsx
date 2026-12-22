/** The answer under way, messages held back and why, and what an answer used. */
import { Info } from "lucide-react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { Button } from "@/components/ui";
import { chatApi, type ChatReply } from "@/lib/api-chat";
import { queryKeys } from "@/lib/events";
import { formatInt, formatLatency, formatUsd } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { useEmergencyStop } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { useSpeakLive } from "@/features/voice/useSpeech";
import { useLiveText } from "./data";
import { RichReply } from "./rich/RichReply";
import { StepButton } from "@/components/Refusal";
import { RELEASE_STOP } from "@/lib/refusals";
import { causeKey, stepForCause, tokensOf, type Held } from "./replies";
import { backendLine } from "@/lib/backendText";
import { BackendReason } from "@/components/BackendReason";

/** Text an employee is writing right now. It is replaced by the finished message. */
export function DraftBubble({ employeeId, reply, fresh }: { employeeId: string; reply: ChatReply; fresh: boolean }) {
  const text = useLiveText(employeeId, reply, fresh);
  useSpeakLive(employeeId, text);
  if (text.trim() === "") return null;
  return (
    // Not announced while it grows: the finished message is read out once.
    <article className="bubble-row is-theirs is-first is-last">
      <div className="bubble">
        <RichReply text={text} streaming />
      </div>
    </article>
  );
}

/** Why a message waits or is held, in plain words; the app's English reason only when there is no code for it. */
export function Cause({ name, cause, reason }: { name: string; cause: string | null; reason: string | null }) {
  const t = useT();
  const { key, known } = causeKey(cause);
  return (
    <>
      {t(key, { name })}
      {!known && reason && <span className="selectable"> {backendLine(reason)}</span>}
    </>
  );
}

/**
 * Messages that wait for the owner's word, with the one button that lets them go.
 * Writing "yes" in the chat does nothing; only this button does.
 */
export function HeldNotice({ employeeId, name, held }: { employeeId: string; name: string; held: Held }) {
  const t = useT();
  const client = useQueryClient();
  const stop = useEmergencyStop();
  const allow = held.needs === "allow";
  const go = useMutation({
    mutationFn: () => (allow ? chatApi.allow(employeeId) : chatApi.sendHeld(employeeId)),
    onError: (e) => toast("error", t("chat.notSent"), e),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.teamChat }),
  });
  const step = stepForCause(held.cause, employeeId);
  const setup = held.needs === "sign_in" || held.needs === "install";
  // While the stop is on, Send would only be refused: say what to do instead.
  const stopped = stop.data?.engaged === true;
  const title = allow ? "chat.allowTitle" : held.needs === "sign_in" ? "chat.signInTitle" : held.needs === "install" ? "chat.installTitle" : "chat.heldTitle";
  return (
    <section className="ask-card held-notice" aria-live="polite">
      <div>
        <h2 className="held-title">{t(title, { name })}</h2>
        <p className="muted">{allow ? t("chat.allowBody", { name }) : stopped ? t("chat.heldWhileStopped") : <Cause name={name} cause={held.cause} reason={held.reason} />}</p>
      </div>
      {stopped ? (
        <div className="held-actions">
          <StepButton step={RELEASE_STOP} />
        </div>
      ) : (
        <div className="held-actions">
          {step && <StepButton step={step} />}
          {setup && (
            <Link to="/external-agents" className="btn btn-primary btn-sm">
              {t(held.needs === "sign_in" ? "chat.signInAction" : "chat.installAction")}
            </Link>
          )}
          <Button size="sm" variant={setup ? "ghost" : "primary"} busy={go.isPending} onClick={() => go.mutate()}>
            {allow ? t("chat.allowAction") : t("chat.sendHeld")}
          </Button>
        </div>
      )}
    </section>
  );
}

/** The answer under way, under the last message: writing, or waiting and why. */
export function ReplyLine({ employeeId, name, reply: r }: { employeeId: string; name: string; reply: ChatReply }) {
  const t = useT();
  const step = stepForCause(r.waits_for, employeeId);
  return (
    <p className="reply-line" role="status">
      {r.state === "working" ? (
        <>
          <span className="chat-dots" aria-hidden>
            <span />
            <span />
            <span />
          </span>
          {t("chat.replyWriting", { name })}
        </>
      ) : (
        <>
          {causeKey(r.waits_for).known ? (
            <Cause name={name} cause={r.waits_for} reason={null} />
          ) : (
            <>
              {t("chat.replyWaiting", { name })}
              {r.reason && <> <BackendReason className="selectable" text={r.reason} /></>}
            </>
          )}{" "}
          {step && <StepButton step={step} />}
        </>
      )}
    </p>
  );
}

export function EndedSilently({ name, reply: r }: { name: string; reply: ChatReply }) {
  const t = useT();
  return (
    <p className="chat-notice" role="note">
      {t(r.state === "stopped" ? "chat.answerStopped" : "chat.answerEmpty", { name })}
      {r.state === "stopped" && r.reason && <> <BackendReason className="selectable" text={r.reason} /></>}
    </p>
  );
}

/** What an answer used, as the employee's own app reported it. Kept apart from billed spend. */
export function AnswerFacts({ id, usage: u }: { id: string; usage: NonNullable<ChatReply["usage"]> }) {
  const t = useT();
  const tokens = tokensOf(u);
  const time = formatLatency(u.duration_ms);
  return (
    <div className="answer-facts" id={id}>
      <Info size={14} aria-hidden />
      <p className="selectable">
        {tokens ? t("chat.usageTokens", { read: formatInt(tokens.read), wrote: formatInt(tokens.wrote), time }) : t("chat.usageTime", { time })}{" "}
        {u.api_list_price_usd !== null && t("chat.usageWorth", { cost: formatUsd(u.api_list_price_usd) })} {!u.counted_in_limits && t("chat.usageNotCounted")}
      </p>
    </div>
  );
}

/** Under an answer written by the employee's own AI app: said plainly, without opening the details. */
export function NotCounted() {
  const t = useT();
  return <p className="bubble-note">{t("chat.notCountedShort")}</p>;
}

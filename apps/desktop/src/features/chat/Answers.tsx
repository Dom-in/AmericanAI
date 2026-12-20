/** The answer under way, messages held back, and what an answer used. */
import { Info } from "lucide-react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "react-router";
import { Button } from "@/components/ui";
import { failText } from "@/components/LoadProblem";
import { Markdown } from "@/features/workspace/Markdown";
import { chatApi, type ChatDelivery, type ChatReply } from "@/lib/api-chat";
import { queryKeys } from "@/lib/events";
import { formatInt, formatLatency, formatUsd } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useLiveText } from "./data";
import { tokensOf, type Held } from "./replies";

/** Text an employee is writing right now. It is replaced by the finished message. */
export function DraftBubble({ employeeId, reply, fresh }: { employeeId: string; reply: ChatReply; fresh: boolean }) {
  const text = useLiveText(employeeId, reply, fresh);
  if (text.trim() === "") return null;
  return (
    // Not announced while it grows: the finished message is read out once.
    <article className="bubble-row is-theirs is-first is-last">
      <div className="bubble">
        <Markdown text={text} />
      </div>
    </article>
  );
}

/** Messages that wait for the owner's word. Writing "yes" in the chat does nothing; only this button does. */
export function HeldNotice({ employeeId, name, held }: { employeeId: string; name: string; held: Held }) {
  const t = useT();
  const client = useQueryClient();
  const allow = held.needs === "allow";
  const go = useMutation({
    mutationFn: () => (allow ? chatApi.allow(employeeId) : chatApi.sendHeld(employeeId)),
    onError: (e) => toast("error", t("chat.notSent"), failText(e)),
    onSettled: () => client.invalidateQueries({ queryKey: queryKeys.teamChat }),
  });
  const setup = held.needs === "sign_in" || held.needs === "install";
  const title = allow ? "chat.allowTitle" : held.needs === "sign_in" ? "chat.signInTitle" : held.needs === "install" ? "chat.installTitle" : "chat.heldTitle";
  return (
    <section className="ask-card held-notice">
      <div>
        <h2 className="held-title">{t(title, { name })}</h2>
        {allow ? <p className="muted">{t("chat.allowBody", { name })}</p> : held.reason && <p className="muted selectable">{held.reason}</p>}
      </div>
      <div className="held-actions">
        {setup && (
          <Link to="/external-agents" className="btn btn-primary btn-sm">
            {t("chat.openSetup")}
          </Link>
        )}
        <Button size="sm" variant={setup ? "ghost" : "primary"} busy={go.isPending} onClick={() => go.mutate()}>
          {allow ? t("chat.allowAction") : t("chat.sendHeld")}
        </Button>
      </div>
    </section>
  );
}

export function DeliveryNote({ name, delivery: d }: { name: string; delivery: ChatDelivery }) {
  const t = useT();
  return (
    <p className="delivery-note">
      {t(d.state === "next_step" ? "chat.deliveryNext" : "chat.deliveryWaiting", { name })}
      {d.reason && <span className="selectable"> {d.reason}</span>}
    </p>
  );
}

export function EndedSilently({ name, reply: r }: { name: string; reply: ChatReply }) {
  const t = useT();
  return (
    <p className="chat-notice" role="note">
      {t(r.state === "stopped" ? "chat.answerStopped" : "chat.answerEmpty", { name })}
      {r.state === "stopped" && r.reason && <span className="selectable"> {r.reason}</span>}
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

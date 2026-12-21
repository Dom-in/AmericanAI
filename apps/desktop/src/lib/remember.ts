/** Which of the owner's messages can become a lesson. Pure, so it is unit tested. */
import type { ChatMessage } from "./api-chat";
import type { ChatLessons, ChatWork } from "./api-learned";

/** `ask`: offered in words, on the latest one. `offer`: a small button beside the message. `done`: it is a lesson already. */
export type Remember = "ask" | "offer" | "done";

/** The work a message can be about: finished before it was written. */
export function workBefore(lessons: ChatLessons | undefined, message: Pick<ChatMessage, "created_at">): ChatWork[] {
  const said = Date.parse(message.created_at);
  return (lessons?.work ?? []).filter((w) => Date.parse(w.finished_at) <= said);
}

/** By message id. Nothing is guessed from the words: every own message after finished work can be used. */
export function rememberable(lessons: ChatLessons | undefined, messages: readonly ChatMessage[]): Map<string, Remember> {
  const out = new Map<string, Remember>();
  if (!lessons?.offered) return out;
  const known = new Set(lessons.remembered);
  let latest = true;
  for (const m of messages.toReversed()) {
    if (m.author.type !== "owner") continue;
    if (known.has(m.id)) out.set(m.id, "done");
    else if (workBefore(lessons, m).length > 0) out.set(m.id, latest ? "ask" : "offer");
    latest = false;
  }
  return out;
}

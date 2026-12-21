/** What the Communication page shows and in which words. No JSX; unit tested in `logic.test.ts`. */
import type { ChatLastMessage, ChatMessage, ChatParticipant } from "@/lib/api-chat";
import type { SignedInUser } from "@/lib/api-session";
import type { PageAt, RecordCompany, RecordConversation, RecordList, RecordPerson, RecordQuery, RecordThread } from "@/lib/api-communication";
import { foldText, plainPreview, shownBody } from "@/features/chat/people";
import { t } from "@/lib/i18n";

export type Me = Pick<SignedInUser, "id" | "role"> | null;

export const NO_QUERY: RecordQuery = { company: null, employee: null, kind: null, archived: false };
export const narrowed = (q: RecordQuery): boolean => !!q.company || !!q.employee || !!q.kind || !!q.archived;

export type People = ReadonlyMap<string, RecordPerson>;
export const peopleById = (companies: readonly RecordCompany[]): People => new Map(companies.flatMap((c) => c.people.map((p) => [p.id, p] as const)));

/** Whether the signed-in person is this participant. Until they are known, the owner is assumed. */
export function isMe(who: ChatParticipant, me: Me): boolean {
  if (who.type === "owner") return me === null || me.role === "owner";
  return who.type === "person" && who.id === me?.id;
}

export function nameOf(who: ChatParticipant, people: People, me: Me): string {
  if (isMe(who, me)) return t("communication.you");
  if (who.type === "employee") return people.get(who.id)?.name ?? t("communication.unknownPerson");
  return t(who.type === "owner" ? "communication.owner" : who.type === "system" ? "communication.app" : "communication.otherUser");
}

/** The employees in a conversation, in the order they joined. */
export const employeesIn = (c: Pick<RecordConversation, "members">): string[] => c.members.flatMap((m) => (m.type === "employee" ? [m.id] : []));

export function titleOf(c: RecordConversation, people: People): string {
  if (c.kind === "announcements") return t("communication.announcements");
  if (c.kind === "task") return c.task_title ?? t("communication.taskTalk");
  if (c.kind === "channel") return c.name;
  const names = employeesIn(c).map((id) => people.get(id)?.name ?? t("communication.unknownPerson"));
  return names.join(" · ");
}

export function previewOf(last: ChatLastMessage | null, people: People, me: Me): string {
  if (!last) return t("communication.nothingYet");
  return t("communication.said", { name: nameOf(last.author, people, me), text: plainPreview(shownBody(last.preview, last.author.type !== "employee")) });
}

export type GroupKey = "channels" | "between" | "mine" | "tasks";
export interface RecordGroup {
  key: GroupKey;
  conversations: RecordConversation[];
  unread: number;
}
const ORDER: readonly GroupKey[] = ["channels", "between", "mine", "tasks"];
const groupOf = (c: RecordConversation): GroupKey => (c.kind === "task" ? "tasks" : c.kind !== "direct" ? "channels" : c.chat_with ? "mine" : "between");

/** Keeps the backend's order (newest first) inside each group; empty groups are left out. */
export function groups(list: Pick<RecordList, "conversations">): RecordGroup[] {
  return ORDER.map((key) => {
    const conversations = list.conversations.filter((c) => groupOf(c) === key);
    return { key, conversations, unread: conversations.reduce((n, c) => n + c.unread, 0) };
  }).filter((g) => g.conversations.length > 0);
}

/** Working people a message here would not reach. */
export function unreached(c: RecordConversation, companies: readonly RecordCompany[]): RecordPerson[] {
  const staff = companies.find((x) => x.id === c.company_id)?.people ?? [];
  const members = new Set(employeesIn(c));
  return staff.filter((p) => !p.retired && !p.reads_channels && (c.kind === "announcements" || members.has(p.id)));
}

// ---- pages of one conversation; `at` opens it in the middle

/** The page above the oldest one loaded, or null when there is none. */
export function olderPage(page: RecordThread, from: PageAt | null): PageAt | null {
  // Pages are fetched again from the newest one down: above "after X" comes the page that ends with X.
  if (from?.at === "after") return { at: "up_to", message_id: from.message_id };
  const first = page.messages[0];
  return page.has_more && first ? { at: "before", message_id: first.id } : null;
}

/** The page below the newest one loaded; null at the newest messages. */
export function newerPage(page: RecordThread, from: PageAt | null): PageAt | null {
  const last = page.messages[page.messages.length - 1];
  if (!last || from === null || from.at === "before") return null;
  return from.at === "up_to" || page.has_more ? { at: "after", message_id: last.id } : null;
}

export function messagesIn(pages: readonly RecordThread[] | undefined): ChatMessage[] {
  const byId = new Map<string, ChatMessage>();
  for (const page of pages ?? []) for (const m of page.messages) byId.set(m.id, m);
  return [...byId.values()].sort((a, b) => a.seq - b.seq);
}

const BEFORE = 50;
const SHOWN = 180;

/** The part of a message around the first word looked for, on one line. */
export function snippet(body: string, query: string): string {
  const text = plainPreview(body);
  const words = foldText(query).split(/\s+/).filter(Boolean);
  // Letters are folded one by one so that places in both texts match.
  const folded = [...text].map((c) => foldText(c) || " ").map((c) => c[0]).join("");
  const at = Math.min(...words.map((w) => folded.indexOf(w)).filter((i) => i >= 0));
  const letters = [...text];
  const from = Number.isFinite(at) && at > BEFORE ? at - BEFORE : 0;
  const part = letters.slice(from, from + SHOWN).join("");
  return `${from > 0 ? "…" : ""}${part}${from + SHOWN < letters.length ? "…" : ""}`;
}

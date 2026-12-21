/**
 * The people column's logic: which conversations to show, in which group and order,
 * and the short texts on a row. No JSX; unit tested in `people.test.ts`.
 */
import type { ChatActivity, ChatCompany, ChatList, ChatLastMessage, ChatRow } from "@/lib/api-chat";
import { formatClock } from "@/lib/format";
import { splitPinned } from "@/features/chat-tools/pins";
import { formatDate, formatRelativeDay, t } from "@/lib/i18n";
import { templateText } from "@/lib/templateText";

/** A row with the company and team it belongs to. */
export interface Person extends ChatRow {
  companyId: string;
  companyName: string;
  teamName: string | null;
}

export type PeopleTab = "all" | "unread";
/** Narrows the list by what people are doing. */
export type PeopleState = "any" | "working" | "needs_you";

export interface PeopleFilter {
  tab: PeopleTab;
  text: string;
  state: PeopleState;
  /** One company, or null for every company. */
  companyId: string | null;
}

export const NO_FILTER: PeopleFilter = { tab: "all", text: "", state: "any", companyId: null };

export interface PeopleGroup {
  /** Stable across sessions: remembers which groups are closed. */
  key: string;
  title: string;
  /** Named only when the list spans several companies. */
  companyName: string | null;
  people: Person[];
  unread: number;
}

export function peopleOf(list: ChatList): Person[] {
  return list.companies.flatMap((c) => {
    const teams = new Map(c.departments.map((d) => [d.id, templateText(d.name)]));
    return c.employees.map((e) => ({ ...e, companyId: c.id, companyName: c.name, teamName: e.department_id ? (teams.get(e.department_id) ?? null) : null }));
  });
}

export function findPerson(list: ChatList | undefined, employeeId: string | undefined): Person | null {
  if (!list || !employeeId) return null;
  return peopleOf(list).find((p) => p.employee_id === employeeId) ?? null;
}

/** Folds case and accents, so "lukasz" finds "Łukasz". */
export function foldText(s: string): string {
  return s.normalize("NFD").replace(/\p{M}/gu, "").replace(/ł/g, "l").replace(/Ł/g, "L").toLowerCase().trim();
}

export function matches(p: Person, f: PeopleFilter): boolean {
  if (f.tab === "unread" && p.unread === 0) return false;
  if (f.companyId && p.companyId !== f.companyId) return false;
  if (f.state === "working" && p.activity.presence !== "working") return false;
  if (f.state === "needs_you" && p.activity.presence !== "waiting_for_you") return false;
  const words = foldText(f.text).split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;
  const hay = foldText([p.name, p.title, p.teamName ?? "", p.companyName].join(" "));
  return words.every((w) => hay.includes(w));
}

/** Newest conversation first; people without one keep their hiring order after them. */
function byRecency(a: Person, b: Person): number {
  const x = a.last_message?.created_at ?? "";
  const y = b.last_message?.created_at ?? "";
  return x === y ? 0 : x < y ? 1 : -1;
}

/**
 * Pinned people, then teams in company order, people without a team first (usually the head of the company),
 * former employees last. Empty groups are left out, and so are archived conversations (see `archivedPeople`).
 */
export function groupPeople(list: ChatList, filter: PeopleFilter, pins: readonly string[] = []): PeopleGroup[] {
  const { pinned, rest: people } = splitPinned(
    peopleOf(list).filter((p) => !p.archived && matches(p, filter)),
    pins,
  );
  const many = list.companies.length > 1;
  const groups: PeopleGroup[] = [];
  const groupOf = (key: string, title: string, companyName: string | null, members: Person[]) => ({ key, title, companyName, people: members, unread: members.reduce((n, p) => n + p.unread, 0) });
  // Their own choice of who comes first, so in the order they pinned them.
  if (pinned.length > 0) groups.push(groupOf("pinned", t("chatTools.pinned"), null, pinned));
  const add = (key: string, title: string, companyName: string | null, members: Person[]) => {
    if (members.length === 0) return;
    groups.push(groupOf(key, title, companyName, [...members].sort(byRecency)));
  };
  const inCompany = (c: ChatCompany) => people.filter((p) => p.companyId === c.id && !p.retired);
  for (const c of list.companies) {
    const mine = inCompany(c);
    const known = new Set(c.departments.map((d) => d.id));
    add(`${c.id}:none`, c.name, null, mine.filter((p) => !p.department_id || !known.has(p.department_id)));
    for (const d of c.departments) add(`${c.id}:${d.id}`, templateText(d.name), many ? c.name : null, mine.filter((p) => p.department_id === d.id));
  }
  add("former", t("chat.formerEmployees"), null, people.filter((p) => p.retired));
  return groups;
}

/** The archived conversations the filter lets through, newest first. */
export function archivedPeople(list: ChatList, filter: PeopleFilter): Person[] {
  return peopleOf(list)
    .filter((p) => p.archived && matches(p, filter))
    .sort(byRecency);
}

/** How many conversations in the list have something unread (not how many messages); archived ones do not count. */
export function unreadChats(list: ChatList | undefined): number {
  return list ? peopleOf(list).filter((p) => p.unread > 0 && !p.archived).length : 0;
}

const dayIndex = (d: Date) => Math.floor(Date.UTC(d.getFullYear(), d.getMonth(), d.getDate()) / 86_400_000);
/** Whole calendar days between two moments on this computer's clock. */
export const daysBetween = (then: Date, now: Date) => dayIndex(now) - dayIndex(then);

/** Time today, "Yesterday", the weekday within a week, then the date. */
export function rowTime(iso: string, now: Date = new Date()): string {
  const then = new Date(iso);
  if (Number.isNaN(then.getTime())) return "";
  const days = daysBetween(then, now);
  if (days <= 0) return formatClock(iso);
  if (days === 1) return formatRelativeDay(1);
  if (days < 7) return formatDate(then, { weekday: "short" });
  return formatDate(then, then.getFullYear() === now.getFullYear() ? { day: "numeric", month: "short" } : { dateStyle: "short" });
}

/** Message text on one line, without Markdown marks. Shown as plain text, never as markup. */
export function plainPreview(text: string): string {
  return text
    // A web page or a picture is shown as a preview in the message; its code says nothing on one line.
    .replace(/```(html|svg)\b[^\n]*\n[\s\S]*?(?:```|$)/gi, (_, kind: string) => ` ${kind.toUpperCase()} `)
    .replace(/```[^\n]*\n?/g, " ")
    .replace(/^\s{0,3}(?:#{1,6}|>|[-*+]|\d+[.)])\s+/gm, "")
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/(\*\*|__|~~|`)/g, "")
    // Tables: the rule under the header goes, the cells stay.
    .replace(/^\s*\|?(?:\s*:?-{3,}:?\s*\|)+(?:\s*:?-{3,}:?)?\s*$/gm, " ")
    .replace(/\|/g, " ")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * What an employee's message says on screen. The built-in trial provider
 * marks its line "[mock:<model>]"; it is shown as one plain sentence in the
 * owner's language, never as the app's technical words.
 */
export function shownBody(text: string, fromOwner: boolean): string {
  return !fromOwner && /^\[mock:[^\]\s]*\]/.test(text) ? t("chat.trialReply") : text;
}

export function previewText(last: ChatLastMessage | null): string {
  if (!last) return t("chat.noMessages");
  const text = plainPreview(shownBody(last.preview, last.author.type === "owner"));
  return last.author.type === "owner" ? t("chat.youSaid", { text }) : text;
}

export function presenceText(a: ChatActivity): string {
  return t(`chat.presence.${a.presence}`);
}

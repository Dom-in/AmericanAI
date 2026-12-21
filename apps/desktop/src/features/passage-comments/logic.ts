/**
 * Passage comments without the DOM: cleaning a quoted passage, turning the
 * comments into one note, and the comments not sent yet. Unit tested.
 */
import { t } from "@/lib/i18n";
import { MAX_NOTE_CHARS } from "@/lib/api-steer";

export interface PassageComment {
  id: number;
  /** The passage, or null for a comment on the whole text. */
  quote: string | null;
  text: string;
}

/** Longest passage quoted in full. A longer one keeps its start and end, enough to find it. */
export const MAX_QUOTE_CHARS = 400;

/** One passage as plain lines: no control or text-direction characters, no blank lines, cut in the middle when long. */
export function cleanQuote(raw: string): string {
  const text = raw
    .split(/\r\n|[\n\r\v\f\u0085\u2028\u2029]/)
    .map((line) => line.replace(/[\p{Cc}\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, " ").replace(/\s+/g, " ").trim())
    .filter((line) => line !== "")
    .join("\n");
  const chars = [...text];
  if (chars.length <= MAX_QUOTE_CHARS) return text;
  const half = Math.floor((MAX_QUOTE_CHARS - 3) / 2);
  return `${chars.slice(0, half).join("").trimEnd()} … ${chars.slice(-half).join("").trimStart()}`;
}

/** The parts a person can pick without selecting text (keyboard and screen reader): cleaned, no blanks, no repeats. */
export function pickable(passages: readonly string[]): string[] {
  return [...new Set(passages.map(cleanQuote).filter((p) => p !== ""))];
}

/**
 * All comments as one note. The quoted text was written by the employee (or
 * came from a file or page it read), and a note speaks for the owner, so every
 * quoted line is marked and the note says that quotes are not instructions.
 */
export function composeNote(title: string, comments: readonly PassageComment[]): string {
  const parts = comments.map((c, i) => {
    const about = c.quote === null ? t("passageComments.aboutWhole") : c.quote.split("\n").map((line) => `> ${line}`).join("\n");
    return `${i + 1}.\n${about}\n${c.text.trim()}`;
  });
  const name = cleanQuote(title).replaceAll("\n", " ");
  return [`${t("passageComments.noteHead", { title: name, count: comments.length })} ${t("passageComments.noteQuotes")}`, ...parts].join("\n\n");
}

/** Length as the backend counts it (Unicode characters). */
export function noteLength(note: string): number {
  return [...note].length;
}

export function fitsInNote(note: string): boolean {
  return noteLength(note) <= MAX_NOTE_CHARS;
}

// --- Comments not sent yet -----------------------------------------------------------------------
// Kept in memory only, so leaving the screen and coming back keeps them. Never written to disk.
const EMPTY: readonly PassageComment[] = [];
const drafts = new Map<string, readonly PassageComment[]>();
const listeners = new Set<() => void>();
let nextId = 1;

function put(key: string, list: readonly PassageComment[]): void {
  if (list.length === 0) drafts.delete(key);
  else drafts.set(key, list);
  listeners.forEach((l) => l());
}

export const commentDrafts = {
  of: (key: string): readonly PassageComment[] => drafts.get(key) ?? EMPTY,
  add: (key: string, quote: string | null, text: string): void => put(key, [...commentDrafts.of(key), { id: nextId++, quote, text: text.trim() }]),
  edit: (key: string, id: number, text: string): void => put(key, commentDrafts.of(key).map((c) => (c.id === id ? { ...c, text: text.trim() } : c))),
  /** Drops these comments: removed by the person, or sent. Others stay. */
  remove: (key: string, ids: readonly number[]): void => put(key, commentDrafts.of(key).filter((c) => !ids.includes(c.id))),
  subscribe: (listener: () => void): (() => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
};

/** Pure helpers for draft cards: what changed, and the arguments as they will be sent. */
import type { DraftField } from "@/lib/api-draft-cards";

/** A text box gives back "\n" for every line break, so a "\r\n" original must not count as a change. */
const lines = (text: string) => text.replace(/\r\n?/g, "\n");

/** Only the texts that differ from the employee's. */
export function changedTexts(fields: readonly DraftField[], texts: Readonly<Record<string, string>>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const f of fields) {
    const text = texts[f.name];
    if (text !== undefined && lines(text) !== lines(f.text)) out[f.name] = text;
  }
  return out;
}

/** Whether a changed text is empty: nothing can be sent then. */
export const hasBlank = (changed: Readonly<Record<string, string>>): boolean => Object.values(changed).some((t) => t.trim() === "");

/** The call's arguments with the changed texts in place: exactly what would run. */
export function withTexts(args: unknown, changed: Readonly<Record<string, string>>): unknown {
  if (Object.keys(changed).length === 0 || typeof args !== "object" || args === null || Array.isArray(args)) return args;
  return { ...args, ...changed };
}

/** Known argument names get a plain label; any other name is shown as it is. */
export function labelKey(name: string): "title" | "description" | "text" | null {
  if (name === "title" || name === "subject") return "title";
  if (name === "summary" || name === "description") return "description";
  if (["body", "text", "message", "comment", "content", "reason"].includes(name)) return "text";
  return null;
}

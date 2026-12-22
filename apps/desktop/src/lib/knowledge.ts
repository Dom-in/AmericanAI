/** Wording and small decisions of the Knowledge Base screen that need no component. */
import type { AttachmentRefusal } from "./api-attachments";
import type { Audience, SaveRefusal } from "./api-knowledge";
import { formatBytes, formatInt } from "./format";
import { plural, t } from "./i18n";

/** What the file dialog offers first. The backend decides by the content. */
export const ACCEPT_TEXT = "text/*,.md,.csv,.json,.log,.yaml,.yml,.xml";
/** Files above this are not even read into memory; the backend's limit is lower. */
export const READ_LIMIT_BYTES = 10 * 1024 * 1024;

export interface Names {
  departments: readonly { id: string; name: string }[];
  /** Everyone who was ever hired; only those who still work here can read. */
  employees: readonly { id: string; name: string; works: boolean }[];
}

/** Who can read a document, in words. `nobody` when no employee can right now for lack of a reader. */
/** Who saved a document. The owner's account is created with the name "Owner" (src-tauri state.rs) until they change it: said in the chosen language. */
export function authorName(author: string): string {
  return author === "Owner" ? t("org.owner") : author;
}

export function audienceLabel(audience: Audience, names: Names | undefined): { text: string; nobody: boolean } {
  const nobody = { text: t("knowledge.readers.nobody"), nobody: true };
  switch (audience.kind) {
    case "company":
      return { text: t("knowledge.readers.everyone"), nobody: false };
    case "department": {
      if (!audience.department) return nobody;
      const name = names?.departments.find((d) => d.id === audience.department)?.name;
      return { text: name ? t("knowledge.readers.department", { name }) : t("knowledge.readers.oneDepartment"), nobody: false };
    }
    case "employees": {
      if (!names) return { text: plural("knowledge.readers.count", audience.employees.length), nobody: false };
      const here = names.employees.filter((e) => e.works && audience.employees.includes(e.id)).map((e) => e.name);
      if (here.length === 0) return nobody;
      return { text: here.length <= 3 ? t("knowledge.readers.only", { names: here.join(", ") }) : plural("knowledge.readers.count", here.length), nobody: false };
    }
  }
}

export function saveRefusalText(r: SaveRefusal): string {
  switch (r.reason) {
    case "no_title":
      return t("knowledge.refused.noTitle");
    case "title_too_long":
      return t("knowledge.refused.titleTooLong", { max: formatInt(r.limit_chars) });
    case "no_text":
      return t("knowledge.refused.noText");
    case "too_long":
      return t("knowledge.refused.tooLong", { count: formatInt(r.chars), max: formatInt(r.limit_chars) });
    case "holds_secret":
      return t("knowledge.refused.secret", { what: r.what });
    case "too_many":
      return t("knowledge.refused.tooMany", { max: formatInt(r.limit) });
    case "no_readers":
      return t("knowledge.refused.noReaders");
    case "reader_not_found":
      return t("knowledge.refused.readerGone");
    case "changed_meanwhile":
      return t("knowledge.refused.changed");
  }
}

export function fileRefusalText(r: AttachmentRefusal): string {
  if (r.reason === "empty") return t("attachments.refused.empty");
  if (r.reason === "too_large") return t("attachments.refused.tooLarge", { limit: formatBytes(r.limit_bytes) });
  return t("knowledge.refused.notText");
}

/** The part of a passage around the first word that matches `query`, on one line. */
export function excerpt(text: string, query: string, max = 180): string {
  const line = text.replace(/\s+/g, " ").trim();
  if (line.length <= max) return line;
  const lower = line.toLowerCase();
  // Endings differ between the search and the text, so the beginning of a word is enough.
  const starts = query
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter((w) => w.length > 2)
    .map((w) => lower.indexOf(w.length > 4 ? w.slice(0, -1) : w))
    .filter((i) => i >= 0);
  const hit = starts.length > 0 ? Math.min(...starts) : 0;
  let from = Math.max(0, Math.min(hit - 40, line.length - max));
  if (from > 0) from = line.indexOf(" ", from) + 1 || from;
  const cut = line.slice(from, from + max);
  return `${from > 0 ? "…" : ""}${cut.trimEnd()}${from + max < line.length ? "…" : ""}`;
}

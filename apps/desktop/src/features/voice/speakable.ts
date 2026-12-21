/**
 * What is read aloud of an answer: its words, without code, addresses, pictures and marks.
 * Numbers and signs become words later, in the backend, where the language is known. Pure.
 */
import { splitReply } from "@/features/chat/rich/split";
import { holdBackUnfinished } from "@/lib/stream";

const FENCE = /^\s*(?:[-*+]\s+|\d+[.)]\s+|>\s*)*(`{3,}|~{3,})/;
const HAS_WORDS = /[\p{L}\p{N}]/u;

function inline(text: string): string {
  return (
    text
      .replace(/!\[[^\]]*\](?:\([^)]*\)|\[[^\]]*\])?/g, "")
      // `[text](address)` and `[text][1]` are the text; `[1]` and `[^1]` point at a source.
      .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
      .replace(/\[([^\]]+)\]\[[^\]]*\]/g, "$1")
      .replace(/\[\^?\d+\]|\[\^[^\]]+\]/g, "")
      .replace(/<(?:https?:|mailto:)[^>\s]*>/gi, "")
      .replace(/<\/?[a-z][^>]*>|<!--.*?-->/gi, "")
      .replace(/\b(?:https?:\/\/|www\.)[^\s<>()]*[^\s<>().,;:!?"'”»]/gi, "")
      .replace(/`+([^`]*)`+/g, "$1")
      .replace(/(\*\*|__|~~)(?=\S)(.*?)(?<=\S)\1/g, "$2")
      .replace(/(^|[\s(„“"])([*_])(?=\S)(.*?)(?<=\S)\2(?=$|[\s).,;:!?”"])/g, "$1$3")
      .replace(/\\([\\`*_{}[\]()#+\-.!|~>])/g, "$1")
      .replace(/\(\s*\)/g, "")
      .replace(/\s+([.,;:!?])/g, "$1")
      .replace(/\s+/g, " ")
      .trim()
  );
}

/** A heading, a list item or a table row is a sentence of its own. */
const sentence = (text: string): string => (HAS_WORDS.test(text) ? (/[.!?…:;,]["')”»]?$/.test(text) ? text : `${text}.`) : "");

function speakBlock(block: string): string[] {
  const out: string[] = [];
  let paragraph: string[] = [];
  let fence: string | null = null;
  const flush = () => {
    if (paragraph.length > 0) out.push(sentence(inline(paragraph.join(" "))));
    paragraph = [];
  };
  for (const raw of block.split("\n")) {
    const mark = FENCE.exec(raw)?.[1];
    if (fence !== null) {
      if (mark && mark[0] === fence[0] && mark.length >= fence.length && raw.trim() === mark) fence = null;
      continue;
    }
    if (mark) {
      flush();
      fence = mark;
      continue;
    }
    const line = raw.replace(/^\s*(?:>\s*)+/, "").trim();
    if (line === "" || /^[-*_=\s]{3,}$/.test(line) || /^\[[^\]]+\]:\s/.test(line)) flush();
    else if (/^\|.*\|$/.test(line)) {
      flush();
      if (!/^[|\s:-]+$/.test(line)) {
        const cells = line.slice(1, -1).split(/(?<!\\)\|/);
        out.push(
          sentence(
            cells
              .map(inline)
              .filter((c) => HAS_WORDS.test(c))
              .join(", "),
          ),
        );
      }
    } else {
      const item = /^(?:#{1,6}\s+|[-*+]\s+(?:\[[ xX]\]\s+)?|(\d+[.)]\s+))(.*)$/.exec(line);
      if (item) {
        flush();
        paragraph.push(`${item[1]?.replace(")", ".") ?? ""}${item[2]!.replace(/\s+#+$/, "")}`);
        if (line.startsWith("#")) flush();
      } else paragraph.push(line);
    }
  }
  flush();
  return out;
}

/** One line per paragraph, heading, list item and table row. Empty when there is nothing to say. */
export function speakable(markdown: string): string {
  return splitReply(markdown).flatMap(speakBlock).filter(Boolean).join("\n");
}

const SENTENCE_END = /[.!?…:]["')”»]*\s+(?=[\p{Lu}\p{N}"„“«¿¡(])|\n/gu;

/** Takes an answer that is still growing and gives each sentence once, as soon as it is complete. */
export class Reader {
  private sent = "";
  private length = 0;

  next(markdown: string, done: boolean): string {
    // Nothing new can be complete without an end of a sentence or a line.
    if (!done && !/[.!?…:\n]/.test(markdown.slice(Math.max(0, this.length - 1)))) return "";
    this.length = markdown.length;
    const text = speakable(done ? markdown : holdBackUnfinished(markdown));
    // Rewritten from the start, which a finished answer may be: what was read stays read.
    if (!text.startsWith(this.sent)) return done ? text.slice(common(text, this.sent)).trim() : "";
    const rest = text.slice(this.sent.length);
    let end = done ? rest.length : 0;
    if (!done) for (const m of rest.matchAll(SENTENCE_END)) end = m.index + m[0].length;
    this.sent += rest.slice(0, end);
    return rest.slice(0, end).trim();
  }

  /** Whether `markdown` is the answer that was being read. */
  isPartOf(markdown: string): boolean {
    return this.sent === "" || speakable(markdown).startsWith(this.sent.trimEnd());
  }
}

/** Where two texts part, back at the start of that sentence. */
function common(a: string, b: string): number {
  let i = 0;
  while (i < a.length && a[i] === b[i]) i += 1;
  return Math.max(0, a.lastIndexOf("\n", i), a.lastIndexOf(". ", i) + 1);
}

/** The backend takes pieces of up to 4000 letters. */
export function pieces(text: string, most = 2000): string[] {
  const out: string[] = [];
  let rest = text;
  while (rest.length > most) {
    const at = Math.max(rest.lastIndexOf("\n", most), rest.lastIndexOf(". ", most) + 1);
    const cut = at > 0 ? at : Math.max(rest.lastIndexOf(" ", most), 0) || most;
    out.push(rest.slice(0, cut));
    rest = rest.slice(cut).trimStart();
  }
  if (rest.trim()) out.push(rest);
  return out;
}

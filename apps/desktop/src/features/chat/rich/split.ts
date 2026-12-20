/**
 * Splitting a reply into blocks that keep their identity while it is being written. Pure.
 * Builds on lib/stream: what is added here keeps tables, citations and huge text steady.
 */
import { holdBackUnfinished, insideFence, splitBlocks } from "@/lib/stream";

/** A block longer than this is shown as plain text: parsing it would freeze the window. */
export const MAX_BLOCK_CHARS = 60_000;

const DEFINITION = /^ {0,3}\[([^\]\n]+)\]:[ \t]+\S.*$/;
const DEFINITION_START = /^ {0,3}\[[^\]\n]+\]:/m;
const FENCE_LINE = /^ {0,3}(`{3,}|~{3,})/;

/** Keeps `splitBlocks` from taking a line inside code for a definition (it then would not split at all). */
const MASK = "\uE000";
const MASKED = /^\uE000(?= {0,3}\[)/gm;

/** Takes one-line link definitions (`[1]: https://…`) out of the text, leaving fenced code alone. */
function takeDefinitions(text: string): { body: string; definitions: { label: string; line: string }[] } {
  const definitions: { label: string; line: string }[] = [];
  if (!DEFINITION_START.test(text)) return { body: text, definitions };
  const kept: string[] = [];
  let fence: string | null = null;
  for (const line of text.split("\n")) {
    const mark = FENCE_LINE.exec(line)?.[1];
    if (mark) {
      if (fence === null) fence = mark;
      else if (mark[0] === fence[0] && mark.length >= fence.length && line.trim() === mark) fence = null;
    }
    const found = fence === null ? DEFINITION.exec(line) : null;
    if (found) definitions.push({ label: found[1]!.toLowerCase(), line });
    else kept.push(fence !== null && DEFINITION_START.test(line) ? MASK + line : line);
  }
  return { body: kept.join("\n"), definitions };
}

/**
 * Blocks of a reply. Definitions are handed only to the blocks that mention them, so a list of
 * sources arriving at the end does not turn the whole reply into one new block. Footnotes are
 * numbered across the document, so a text that has them stays whole.
 */
export function splitReply(text: string): string[] {
  const { body, definitions } = takeDefinitions(text);
  if (definitions.some((d) => d.label.startsWith("^"))) return splitBlocks(text);
  return splitBlocks(body).map((masked) => {
    const block = masked.replace(MASKED, "");
    const lower = block.toLowerCase();
    const used = definitions.filter((d) => lower.includes(`[${d.label}]`));
    return used.length === 0 ? block : `${block}\n\n${used.map((d) => d.line).join("\n")}`;
  });
}

/**
 * While a table's first two lines are still arriving it would flash as a paragraph full of bars.
 * Hides that start until the rule line is complete (its line break has arrived). Live view only.
 */
export function holdBackTableStart(text: string): string {
  if (insideFence(text)) return text;
  const lines = text.split("\n");
  let start = lines.length - 1;
  while (start > 0 && lines[start - 1]!.trim() !== "") start -= 1;
  const head = lines.findIndex((line, i) => i >= start && /^ {0,3}\|/.test(line));
  if (head < 0) return text;
  const arrived = lines.length - head;
  // The rule line is judged only when finished; anything else after the header is not a table.
  if (arrived > 2 || (arrived === 2 && lines[head + 1] !== "" && !/^[ \t|:-]+$/.test(lines[head + 1]!))) return text;
  return lines.slice(0, head).join("\n");
}

/** A source line still being typed would redraw every block that cites it; wait for its line break. */
function holdBackDefinition(text: string): string {
  const start = text.lastIndexOf("\n") + 1;
  return /^ {0,3}\[[^\]\n]+\](?::.*)?$/.test(text.slice(start)) && !insideFence(text) ? text.slice(0, start) : text;
}

/** What the live view shows of a reply that is still arriving. */
export function liveText(text: string): string {
  return holdBackTableStart(holdBackDefinition(holdBackUnfinished(text)));
}

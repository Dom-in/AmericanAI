/**
 * Streaming text helpers. Pure.
 *
 * A reply is rendered as a list of top-level Markdown blocks so that finished
 * blocks keep their identity (and are not re-parsed) while the last one grows.
 */

const FENCE = /^ {0,3}(`{3,}|~{3,})/;
/** Reference-style definitions resolve across blocks, so such a text is kept whole. */
const REFERENCE_DEFINITION = /^ {0,3}\[[^\]\n]+\]:\s/m;

/**
 * Split Markdown into top-level blocks at blank lines. Fenced code is never
 * split, and an indented line after a blank line stays with the block above
 * (it continues a list item). Joining the result with blank lines renders the
 * same document.
 */
export function splitBlocks(text: string): string[] {
  if (REFERENCE_DEFINITION.test(text)) return text.trim() === "" ? [] : [text];
  const lines = text.split("\n");
  const blocks: string[] = [];
  let current: string[] = [];
  let fence: string | null = null;
  let pendingBlank = 0;

  const flush = () => {
    if (current.length > 0) blocks.push(current.join("\n"));
    current = [];
  };

  for (const line of lines) {
    const fenceMatch = FENCE.exec(line);
    if (fence !== null) {
      current.push(line);
      if (fenceMatch && fenceMatch[1]![0] === fence[0] && fenceMatch[1]!.length >= fence.length && line.trim() === fenceMatch[1]) fence = null;
      continue;
    }
    if (line.trim() === "") {
      if (current.length > 0) pendingBlank += 1;
      continue;
    }
    if (pendingBlank > 0) {
      const continuesAbove = /^(?: {2,}|\t)/.test(line);
      if (continuesAbove) for (let i = 0; i < pendingBlank; i++) current.push("");
      else flush();
      pendingBlank = 0;
    }
    current.push(line);
    if (fenceMatch) fence = fenceMatch[1]!;
  }
  flush();
  return blocks;
}

/** Whether the text ends inside an unclosed code fence. */
export function insideFence(text: string): boolean {
  let fence: string | null = null;
  for (const line of text.split("\n")) {
    const m = FENCE.exec(line);
    if (!m) continue;
    if (fence === null) fence = m[1]!;
    else if (m[1]![0] === fence[0] && m[1]!.length >= fence.length && line.trim() === m[1]) fence = null;
  }
  return fence !== null;
}

/**
 * While a reply is still arriving, hide syntax that is only half typed at the
 * very end (an unfinished link or image, a dangling emphasis or code marker),
 * so it does not flash as literal characters before it completes.
 * Nothing is removed from the stored reply; this affects the live view only.
 */
export function holdBackUnfinished(text: string): string {
  if (insideFence(text)) return text;
  const lineStart = text.lastIndexOf("\n") + 1;
  let line = text.slice(lineStart);
  // An unfinished link or image: "[label", "[label](", "[label](http://exa"
  const link = /!?\[[^\]\n]{0,200}(?:\]\([^)\n]{0,500})?$/.exec(line);
  if (link) line = line.slice(0, link.index);
  else {
    // A dangling opener such as "**" or "`" with nothing after it yet.
    const marker = /(?:^|\s)(\*{1,3}|_{1,3}|`{1,2}|~~)$/.exec(line);
    if (marker) line = line.slice(0, line.length - marker[1]!.length);
  }
  return text.slice(0, lineStart) + line;
}

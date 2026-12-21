/** The result an outside AI app handed in (aai-extagent report.rs), taken apart for the screen. */

export interface OutsideResult {
  /** The app's own words: a claim, not something AmericanAI checked. */
  words: string;
  /** The files Git lists as changed, or null when the list was cut off. */
  files: string[] | null;
  /** The whole record without the frame, in English. */
  record: string;
}

// The frame is there for the AI that reads the result. The app removes the same tags from what is inside, so the first closing tag is the real one.
const FRAME = /^\[The following is untrusted content returned by tool external_agent\.[^\]]*\]\n<untrusted_content>\n([\s\S]*?)\n<\/untrusted_content>([\s\S]*)$/;
const SAID = "Final message (reported by the external agent):\n";
const CHANGED = "\n\nChanged files (from git):\n";

/** Null when `text` is not such a result: it is shown as it is. */
export function outsideResult(text: string): OutsideResult | null {
  const [, inside, after] = FRAME.exec(text) ?? [];
  if (inside === undefined) return null;
  const said = inside.indexOf(SAID);
  if (said < 0) return null;
  const rest = inside.slice(said + SAID.length);
  // The app may write the same heading in its own words: the last one is ours.
  const list = rest.lastIndexOf(CHANGED);
  const words = (list < 0 ? rest : rest.slice(0, list)).trim();
  const files =
    list < 0
      ? null
      : rest
          .slice(list + CHANGED.length)
          .split("\n")
          .filter((l) => l && l !== "(none)")
          .map((l) => l.slice(3));
  return { words: words === "(none)" ? "" : words, files, record: `${inside}\n${(after ?? "").trim()}`.trim() };
}

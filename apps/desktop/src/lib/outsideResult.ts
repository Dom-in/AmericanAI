/** The result an outside AI app handed in (aai-extagent report.rs), taken apart for the screen. */

export interface OutsideResult {
  /** The app's own words: a claim, not something AmericanAI checked. */
  words: string;
  /** The whole record without the frame, in English. */
  record: string;
}

// The frame is there for the AI that reads the result. The app removes the same tags from what is inside, so the first closing tag is the real one.
const FRAME = /^\[The following is untrusted content returned by tool external_agent\.[^\]]*\]\n<untrusted_content>\n([\s\S]*?)\n<\/untrusted_content>([\s\S]*)$/;
// The app's message comes last, after everything AmericanAI wrote itself, so all that follows the first heading is its own.
// No list of files is read out of this text: the approvals show the files Git lists, read apart from it.
const SAID = /(?:^|\n)Final message \(reported by the external agent\):\n/;

/** Null when `text` is not such a result: it is shown as it is. */
export function outsideResult(text: string): OutsideResult | null {
  const [, inside, after] = FRAME.exec(text) ?? [];
  if (inside === undefined) return null;
  const said = SAID.exec(inside);
  if (!said) return null;
  const words = inside.slice(said.index + said[0].length).trim();
  return { words: words === "(none)" ? "" : words, record: `${inside}\n${(after ?? "").trim()}`.trim() };
}

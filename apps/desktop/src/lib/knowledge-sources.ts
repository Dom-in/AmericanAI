/** The sources of an answer: links to what the app handed over, and names the employee only claims. */
import type { AnswerSources, KnowledgeSource } from "./api-knowledge";

/** "(source: "Return policy")" in the app's languages, as employees are asked to write it. */
const CITED = /\(\s*(?:sources?|źródł[oa]|käll(?:a|or)|quellen?|fuentes?|sources?|джерел[оа]|fontes?)\s*:\s*([^()]*)\)/giu;
const QUOTED = /["“”„«»]\s*([^"“”„«»]+?)\s*["“”„«»]/gu;

export function citedTitles(text: string): string[] {
  const titles = [...text.matchAll(CITED)].flatMap((c) => [...c[1]!.matchAll(QUOTED)].map((q) => q[1]!));
  return [...new Set(titles)];
}

const same = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: "base" }) === 0;

/**
 * Names the answer gives as a source that the app did not hand over. Nothing
 * is claimed when some documents may not be named to this person.
 */
export function claimedOnly(text: string, sources: AnswerSources): string[] {
  if (sources.hidden > 0) return [];
  return citedTitles(text).filter((title) => !sources.documents.some((d) => same(d.title, title)));
}

/** To the document, with the parts that were handed over marked while the text is still the same. */
export function documentLink(s: KnowledgeSource): string {
  const params = new URLSearchParams({ document: s.document });
  if (s.state === "unchanged") params.set("parts", s.parts.map(([a, b]) => (a === b ? `${a}` : `${a}-${b}`)).join("."));
  return `/knowledge?${params}`;
}

/** The part numbers of `documentLink`; anything else in the address is ignored. */
export function markedParts(raw: string | null): [number, number][] {
  return (raw ?? "")
    .split(".")
    .map((p) => /^(\d{1,6})(?:-(\d{1,6}))?$/.exec(p))
    .filter((m) => m !== null)
    .map((m) => [Number(m[1]), Number(m[2] ?? m[1])]);
}

/** The text in pieces, those of `parts` marked. `partChars`: characters (not UTF-16 units) in each part. */
export function markParts(body: string, partChars: readonly number[], parts: readonly (readonly [number, number])[]): { text: string; marked: boolean }[] {
  const chars = [...body];
  const out: { text: string; marked: boolean }[] = [];
  let at = 0;
  partChars.forEach((length, i) => {
    const text = chars.slice(at, at + length).join("");
    at += length;
    const marked = parts.some(([a, b]) => a <= i + 1 && i + 1 <= b);
    const last = out.at(-1);
    if (last?.marked === marked) last.text += text;
    else out.push({ text, marked });
  });
  if (at < chars.length) out.push({ text: chars.slice(at).join(""), marked: false });
  return out;
}

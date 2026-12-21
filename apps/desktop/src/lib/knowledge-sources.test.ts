import { describe, expect, it } from "vitest";
import type { KnowledgeSource } from "./api-knowledge";
import { citedTitles, claimedOnly, documentLink, markParts, markedParts } from "./knowledge-sources";

const source = (over: Partial<KnowledgeSource> = {}): KnowledgeSource => ({ document: "d1", title: "Return policy", version: 1, parts: [[1, 1]], state: "unchanged", saved_at: null, same_name: false, ...over });

describe("sources of an answer", () => {
  it("reads the names an answer gives, in the languages of the app", () => {
    expect(citedTitles('30 days (source: "Return policy").')).toEqual(["Return policy"]);
    expect(citedTitles("30 dni (źródło: „Zasady zwrotów”) i (Źródła: „A”, „B”)")).toEqual(["Zasady zwrotów", "A", "B"]);
    expect(citedTitles('He said "Return policy" (see above)')).toEqual([]);
  });

  it("points out only names the app did not hand over", () => {
    const text = '(source: "return policy") (source: "Secret plan")';
    expect(claimedOnly(text, { documents: [source()], hidden: 0 })).toEqual(["Secret plan"]);
    expect(claimedOnly(text, { documents: [], hidden: 0 })).toEqual(["return policy", "Secret plan"]);
    expect(claimedOnly(text, { documents: [], hidden: 1 })).toEqual([]);
  });

  it("links to the document by id and marks parts only of the same text", () => {
    const parts: [number, number][] = [[2, 2], [4, 6]];
    const link = documentLink(source({ parts }));
    const params = new URLSearchParams(link.split("?")[1]);
    expect(params.get("document")).toBe("d1");
    expect(markedParts(params.get("parts"))).toEqual(parts);
    expect(documentLink(source({ parts, state: "changed" }))).toBe("/knowledge?document=d1");
    expect(markedParts("x.1-.<b>")).toEqual([]);
  });

  it("marks parts by characters", () => {
    expect(markParts("a😀bcd", [2, 1, 2], [[2, 2]])).toEqual([
      { text: "a😀", marked: false },
      { text: "b", marked: true },
      { text: "cd", marked: false },
    ]);
  });
});

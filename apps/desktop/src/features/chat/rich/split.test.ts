import { describe, expect, it } from "vitest";
import { liveText, splitReply } from "./split";

const REPLY = [
  "## Plan",
  "The team is ready, see [the notes][1].",
  "",
  "| Channel | Copy |",
  "|---|---|",
  "| Blog | ✓ |",
  "| X | ✗ |",
  "",
  "- [x] one",
  "- [ ] two",
  "",
  "```ts",
  "const a = 1;",
  "",
  "const b = 2;",
  "```",
  "",
  "Last words.",
  "",
  "[1]: https://example.com/notes",
  "",
].join("\n");

describe("splitReply", () => {
  it("gives a source line only to the blocks that cite it", () => {
    const blocks = splitReply(REPLY);
    expect(blocks).toHaveLength(5);
    expect(blocks[0]).toContain("[1]: https://example.com/notes");
    expect(blocks.slice(1).join("\n")).not.toContain("[1]:");
  });

  it("leaves something that looks like a source line inside code alone", () => {
    const text = "Intro\n\n```\n[1]: not-a-link\n```";
    expect(splitReply(text)).toEqual(["Intro", "```\n[1]: not-a-link\n```"]);
  });

  it("keeps a text with footnotes whole, because they are numbered across it", () => {
    expect(splitReply("A[^1]\n\nB\n\n[^1]: note")).toHaveLength(1);
  });
});

describe("streaming", () => {
  it("never changes a finished block while the reply grows, except to resolve a cited source once", () => {
    let previous: string[] = [];
    let changes = 0;
    for (let end = 1; end <= REPLY.length; end++) {
      const now = splitReply(liveText(REPLY.slice(0, end)));
      previous.slice(0, -1).forEach((block, i) => {
        if (now[i] !== block) changes += 1;
      });
      previous = now;
    }
    expect(changes).toBe(1);
    expect(previous).toEqual(splitReply(REPLY));
  });

  it("hides a table until its rule line is complete, so it never flashes as bars", () => {
    expect(liveText("Intro\n\n| A | B")).toBe("Intro\n\n".slice(0, -1));
    expect(liveText("Intro\n\n| A | B |\n|--")).not.toContain("|");
    expect(liveText("Intro\n\n| A | B |\n|---|---|\n")).toContain("|---|---|");
  });

  it("shows a line that starts with a bar but is not a table", () => {
    expect(liveText("| just text\nand more")).toBe("| just text\nand more");
  });

  it("does not touch bars inside code", () => {
    expect(liveText("```\n| a")).toBe("```\n| a");
  });
});

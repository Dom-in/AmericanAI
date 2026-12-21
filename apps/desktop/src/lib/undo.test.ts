import { afterEach, describe, expect, it } from "vitest";
import { invalidationsFor, queryKeys } from "./events";
import { setLocale } from "./i18n";
import { noDiffText, shownDiff, shownPath } from "./undo";

const ID = "01a2994d-336d-7076-8380-42f87dcf9864";

describe("file names on Undo changes", () => {
  it("leave out the folder named after the company's id, with either separator", () => {
    expect(shownPath(`${ID}/teksty/kontakt.md`)).toBe("teksty/kontakt.md");
    expect(shownPath(`${ID}\\strona.md`)).toBe("strona.md");
  });
  it("keep every other folder", () => {
    expect(shownPath("sklep/strona.md")).toBe("sklep/strona.md");
    expect(shownPath(`sklep/${ID}/a.md`)).toBe(`sklep/${ID}/a.md`);
  });
  it("change only the two header lines of the line-by-line view", () => {
    const diff = `--- a/${ID}/a.md\n+++ b/${ID}/a.md\n@@ -1 +1 @@\n-${ID}/x\n+${ID}/y`;
    expect(shownDiff(diff)).toBe(`--- a/a.md\n+++ b/a.md\n@@ -1 +1 @@\n-${ID}/x\n+${ID}/y`);
    expect(shownDiff(`--- /dev/null\n+++ b/${ID}/a.md`)).toBe("--- /dev/null\n+++ b/a.md");
  });
});

describe("Undo changes", () => {
  afterEach(() => setLocale("en"));
  it("loads its list again when work ends, however it ends", () => {
    for (const kind of ["agent_completed", "agent_failed", "agent_paused", "agent_blocked"] as const) expect(invalidationsFor({ kind })).toContain(queryKeys.undo);
  });
  it("says in the owner's language why there is no line-by-line view", async () => {
    await setLocale("pl");
    expect(noDiffText("binary file")).toContain("To nie jest plik tekstowy");
    expect(noDiffText("too large to show line by line")).toContain("za duże");
    expect(noDiffText("too many changed lines to show")).toContain("za duże");
  });
});

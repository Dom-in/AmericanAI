import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "./i18n";
import { audienceLabel, authorName, excerpt, fileRefusalText, saveRefusalText, type Names } from "./knowledge";

const names: Names = {
  departments: [{ id: "d1", name: "Sales" }],
  employees: ["Ann", "Ben", "Cid", "Dee", "Eve"].map((name, i) => ({ id: `e${i}`, name, works: name !== "Eve" })),
};
const people = (...employees: string[]) => audienceLabel({ kind: "employees", employees }, names);

describe("audienceLabel", () => {
  it("names who can read it", () => {
    expect(audienceLabel({ kind: "company" }, names)).toEqual({ text: "Everyone in the company", nobody: false });
    expect(audienceLabel({ kind: "department", department: "d1" }, names).text).toBe("Department: Sales");
    expect(people("e0", "e1").text).toBe("Only: Ann, Ben");
    expect(people("e0", "e1", "e2", "e3").text).toBe("4 employees");
  });

  it("says when nobody is left to read it", () => {
    expect(audienceLabel({ kind: "department", department: null }, names).nobody).toBe(true);
    expect(people().nobody).toBe(true);
    // Eve left the company.
    expect(people("e4").nobody).toBe(true);
    expect(people("e0", "e4").text).toBe("Only: Ann");
  });

  it("does not claim that nobody can read while the names still load", () => {
    expect(audienceLabel({ kind: "employees", employees: ["e0"] }, undefined)).toEqual({ text: "1 employee", nobody: false });
  });
});

describe("refusals", () => {
  it("say what to do", () => {
    expect(saveRefusalText({ reason: "holds_secret", what: "github token" })).toContain("github token");
    expect(saveRefusalText({ reason: "too_long", chars: 200001, limit_chars: 200000 })).toMatch(/200.001/);
    expect(fileRefusalText({ reason: "not_supported" })).toContain("PDF");
  });
});

describe("excerpt", () => {
  const long = `${"Lorem ipsum dolor. ".repeat(30)}Customers may return a kettle within 30 days. ${"Sed ut unde. ".repeat(30)}`;

  it("shows the text around the match, also with another ending", () => {
    for (const q of ["kettles", "KETTLE"]) {
      const e = excerpt(long, q);
      expect(e).toContain("kettle within 30 days");
      expect(e.length).toBeLessThanOrEqual(182);
      expect(e.startsWith("…") && e.endsWith("…")).toBe(true);
    }
  });

  it("starts at the beginning when nothing matches, and keeps short text whole", () => {
    expect(excerpt(long, "zebra").startsWith("Lorem ipsum")).toBe(true);
    expect(excerpt("a\n\n b", "x")).toBe("a b");
  });
});

describe("authorName", () => {
  afterEach(() => setLocale("en"));

  it("says the owner's default name in the chosen language, and any other name as it is", async () => {
    await setLocale("pl");
    expect(authorName("Owner")).toBe("Właściciel");
    expect(authorName("Dana")).toBe("Dana");
  });
});

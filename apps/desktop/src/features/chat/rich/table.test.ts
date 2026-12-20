import { describe, expect, it } from "vitest";
import { guardFormula, toCsv, toMarkdown } from "./table";

describe("spreadsheet formulas", () => {
  it.each(["=1+1", "+1", "-1", "@SUM(A1)", "=HYPERLINK(\"https://evil.test\",\"x\")", "  =1", "\t=1", "\r=1", "\u0000=1", "\u200B=1", "\uFEFF=1", "＝1", "＋1", "－1", "＠x", "−1"])(
    "makes %j text",
    (cell) => expect(guardFormula(cell)).toBe(`'${cell}`),
  );

  it.each(["plain", "a=b", "1-2", "", "'quoted"])("leaves %j as it is", (cell) => expect(guardFormula(cell)).toBe(cell));
});

describe("toCsv", () => {
  it("quotes every cell, doubles quotes and ends lines with CRLF", () => {
    expect(toCsv([["a", 'say "hi"'], ["1,5", "two\nlines"]])).toBe('"a","say ""hi"""\r\n"1,5","two\nlines"');
  });

  it("cannot be split into a new formula cell by any list separator", () => {
    expect(toCsv([["x;=cmd|' /C calc'!A0"], ["x\t=1"], ['",=1']])).toBe('"x;=cmd|\' /C calc\'!A0"\r\n"x\t=1"\r\n""",=1"');
  });

  it("guards the header row too", () => {
    expect(toCsv([["=head"], ["-5"]])).toBe('"\'=head"\r\n"\'-5"');
  });
});

describe("toMarkdown", () => {
  it("writes a table that parses back, with bars escaped and line breaks folded", () => {
    expect(toMarkdown([["A", "B"], ["a|b", "c\nd"]])).toBe("| A | B |\n| --- | --- |\n| a\\|b | c d |");
    expect(toMarkdown([])).toBe("");
  });
});

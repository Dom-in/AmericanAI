import { describe, expect, it } from "vitest";
import linesSource from "../../../../../crates/aai-app/src/unasked/lines.rs?raw";
import testsSource from "../../../../../crates/aai-app/src/unasked/tests.rs?raw";
import type { LineAnswer } from "@/lib/api-unasked";
import { LINE_KEYS, byAnswer, exportTexts, lineText } from "./rules";

const line = (over: Partial<LineAnswer>): LineAnswer => ({ key: "read_files", tool_name: null, app: null, answer: "alone", reason: "routine", ...over });

describe("what an employee may do", () => {
  it("has words for every line the backend can send, and no others", () => {
    const table = linesSource.split("fn known()")[1]?.split("const NOT_FOR_MODELS")[0] ?? "";
    const backend = [...table.matchAll(/\(\s*"([a-z_]+)",\s*(?:FilesRead|FilesChange|Programs|Internet|Messages|Git|OwnWork|Other),/g)].map((m) => m[1]);
    expect(backend.length).toBeGreaterThan(30);
    expect([...LINE_KEYS]).toEqual(backend);
  });

  it("sends every word the saved file needs", () => {
    const words = testsSource.split("fn texts()")[1]?.split("ExportTexts(")[0] ?? "";
    const plain = [...(words.split("let mut add")[0] ?? "").matchAll(/"([a-z_]+)"/g)].map((m) => m[1]);
    expect(plain.length).toBeGreaterThan(8);
    const texts = exportTexts();
    for (const key of plain) expect(texts[key ?? ""], key).toBeTruthy();
    for (const text of Object.values(texts)) expect(text).not.toMatch(/^unasked\.|\n/);
  });

  it("puts what is done alone first and leaves out empty parts", () => {
    const parts = byAnswer([line({ answer: "never" }), line({ answer: "alone", key: "write_files" })]);
    expect(parts.map((p) => p.answer)).toEqual(["alone", "never"]);
  });

  it("names a connected app's tool after the app", () => {
    expect(lineText(line({ key: "tool", tool_name: "create_issue", app: "Tracker" }))).toBe("Tracker: create_issue");
    expect(lineText(line({}))).toBe("open and search files");
  });
});

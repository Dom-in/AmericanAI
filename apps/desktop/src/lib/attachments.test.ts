import { describe, expect, it } from "vitest";
import type { Attachment, AttachmentCheck } from "./api-attachments";
import { MAX_FILES, base64ToText, blockStrayFileDrops, fileToBase64, fitFiles, pastedFiles, refusalText, sendNotes, type DraftFile } from "./attachments";

const stored = (id: string, kind: Attachment["kind"]): Attachment => ({ id, name: `${id}.x`, kind, media_type: "image/png", size_bytes: 3, created_at: "2026-12-20T10:00:00Z" });
const draft = (id: string, kind: Attachment["kind"] = "image"): DraftFile => ({ key: id, name: `${id}.x`, size: 3, state: "ready", attachment: stored(id, kind) });
const check = (over: Partial<AttachmentCheck> = {}): AttachmentCheck => ({
  provider: "Anthropic",
  account_name: "Work",
  model_id: "m1",
  on_this_computer: false,
  sees_pictures: "yes",
  blocked: false,
  may_hold_secrets: [],
  earlier_files: 0,
  earlier_files_new_here: 0,
  ...over,
});

describe("sendNotes", () => {
  it("always says which provider gets the files", () => {
    const notes = sendNotes([draft("a")], check());
    expect(notes).toHaveLength(1);
    expect(notes[0]?.text).toContain("Anthropic");
    expect(notes[0]?.text).toContain("Work");
  });

  it("says when nothing leaves the computer, and then names no provider", () => {
    const notes = sendNotes([draft("a")], check({ on_this_computer: true }));
    expect(notes.map((n) => n.text).join()).not.toContain("Anthropic");
  });

  it("puts the reason sending is blocked first", () => {
    const notes = sendNotes([draft("a")], check({ sees_pictures: "no", blocked: true }));
    expect(notes[0]).toMatchObject({ tone: "block" });
    expect(notes[0]?.text).toContain("m1");
  });

  it("admits when it is unknown whether a model sees pictures, only for pictures", () => {
    expect(sendNotes([draft("a")], check({ sees_pictures: "unknown" }))[0]?.tone).toBe("warn");
    expect(sendNotes([draft("a", "text")], check({ sees_pictures: "unknown" }))[0]?.tone).toBe("info");
  });

  it("names files that look like they hold a secret, and earlier files that go again", () => {
    const notes = sendNotes([draft("a", "text"), draft("b", "text")], check({ may_hold_secrets: ["b"], earlier_files: 2 }));
    expect(notes.filter((n) => n.tone === "warn").map((n) => n.text)).toEqual([expect.stringContaining("b.x")]);
    expect(notes.at(-1)?.text).toContain("2 earlier files");
  });
});

describe("earlier files and a new account", () => {
  it("says so without any new file, and names who gets them", () => {
    const notes = sendNotes([], check({ earlier_files: 3, earlier_files_new_here: 2 }));
    expect(notes).toHaveLength(1);
    expect(notes[0]?.tone).toBe("warn");
    for (const word of ["2 earlier files", "Anthropic", "Work"]) expect(notes[0]?.text).toContain(word);
  });

  it("says nothing when that account already has them", () => {
    expect(sendNotes([], check({ earlier_files: 3 }))).toEqual([]);
  });
});

describe("taking files", () => {
  it("leaves room for MAX_FILES, not counting files that failed", () => {
    const four = ["a", "b", "c", "d"].map((id) => draft(id));
    expect(fitFiles(four, [1, 2, 3])).toEqual({ take: [1], over: 2 });
    const failed: DraftFile = { key: "f", name: "f", size: 1, state: "failed" };
    expect(fitFiles([failed], Array.from({ length: MAX_FILES }, (_, i) => i)).over).toBe(0);
  });

  it("takes pasted files, but never in place of pasted text", () => {
    const file = { name: "image.png" } as File;
    const data = (text: string) => ({ files: [file] as unknown as FileList, getData: () => text });
    expect(pastedFiles(data(""))).toEqual([file]);
    expect(pastedFiles(data("cells from a spreadsheet"))).toEqual([]);
    expect(pastedFiles(null)).toEqual([]);
  });

  it("has words for every refusal", () => {
    const texts = [refusalText({ reason: "empty" }), refusalText({ reason: "too_large", limit_bytes: 2048 }), refusalText({ reason: "not_supported" }), refusalText({ reason: "too_many_waiting", limit_files: 20, limit_bytes: 40 * 1024 * 1024 })];
    expect(texts[3]).toContain("20");
    expect(texts[1]).toContain("2.00 KB");
    expect(texts.every((x) => !x.startsWith("attachments."))).toBe(true);
  });
});

describe("blockStrayFileDrops", () => {
  it("stops files dropped anywhere, but not other drags or drops a screen took", () => {
    const handlers = new Map<string, (e: DragEvent) => void>();
    blockStrayFileDrops({ addEventListener: (type: string, fn: unknown) => void handlers.set(type, fn as (e: DragEvent) => void) } as unknown as Window);
    const fire = (type: string, types: string[], defaultPrevented = false) => {
      let stopped = false;
      const dataTransfer = { types, dropEffect: "copy" };
      handlers.get(type)?.({ dataTransfer, defaultPrevented, preventDefault: () => (stopped = true) } as unknown as DragEvent);
      return [stopped, dataTransfer.dropEffect];
    };
    for (const type of ["dragover", "drop"]) {
      expect(fire(type, ["Files"])).toEqual([true, "none"]);
      expect(fire(type, ["text/plain"])).toEqual([false, "copy"]);
      expect(fire(type, ["Files"], true)).toEqual([false, "copy"]);
    }
  });
});

describe("base64", () => {
  it("keeps every byte of files larger than one piece, and UTF-8 text", async () => {
    const bytes = Uint8Array.from({ length: 100_000 }, (_, i) => i % 256);
    const back = Uint8Array.from(atob(await fileToBase64(new Blob([bytes]))), (c) => c.charCodeAt(0));
    expect(back).toEqual(bytes);
    expect(base64ToText(await fileToBase64(new Blob(["zażółć"])))).toBe("zażółć");
  });
});

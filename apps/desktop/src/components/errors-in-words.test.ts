/** A failure is told in the owner's language; the English the backend wrote is one click away. */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { AppError, type ErrorCode } from "@/lib/api";
import { backendText } from "@/lib/backendText";
import { setLocale } from "@/lib/i18n";
import { ErrorState } from "./ui";

afterEach(() => setLocale("en"));

const show = (code: ErrorCode, message: string) => renderToStaticMarkup(createElement(ErrorState, { error: new AppError({ code, message, provider_kind: null, retry_after_secs: null }), title: "T" }));

describe("ErrorState", () => {
  it("translates an error with a known code and keeps the English behind Details", async () => {
    await setLocale("pl");
    const html = show("not_found", "task not found: 00000000-0000-7000-8000-000000000000");
    expect(html).toContain("Nie znaleziono tego elementu.");
    expect(html).not.toContain("task not found");
    expect(html).toContain('aria-expanded="false"');
  });

  it("never shows storage internals as the message", async () => {
    await setLocale("pl");
    expect(show("storage", "storage error: disk I/O error (code: 10)")).not.toContain("disk I/O");
  });

  it("drops the technical prefix and has no Details button when it says nothing more", () => {
    const html = show("invalid", "invalid input: the name is empty");
    expect(html).toContain("the name is empty");
    expect(html).not.toContain("invalid input");
    expect(html).not.toContain("aria-expanded");
  });
});

describe("backup sentences", () => {
  it.each([
    ["storage error: the archive is corrupt: compressed stream: corrupt deflate stream", "backup.damaged"],
    ["storage error: the archive is truncated: the file is empty", "backup.damaged"],
    ["invalid input: not an AmericanAI backup archive: the file is neither a gzip stream nor an age-encrypted file", "backup.notArchive"],
    ["invalid input: D:/x/nope.aaibak is not a backup file", "backup.notArchive"],
    ['data root "workspaces" was backed up without content matching ["target", "node_modules"]; that content will be absent after the restore', "backup.skipped"],
    ["The restore you staged was not applied because the staged data could not be trusted (x). Your data was not changed and the staged restore was removed.", "backup.unusable"],
  ])("knows %s", async (raw, key) => {
    await setLocale("pl");
    const shown = backendText(raw);
    expect(shown.key).toBe(key);
    expect(shown.text).not.toMatch(/archive|restore/);
  });
});

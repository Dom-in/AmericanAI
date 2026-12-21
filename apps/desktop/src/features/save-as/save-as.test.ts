/** "Save as…": the button, its two choices, the words of the file and what goes to the backend. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { saveAsApi, utcOffsetMinutes } from "@/lib/api-save-as";
import { LOCALES, loadLocale, messagesOf, setLocale } from "@/lib/i18n";
import { SaveAsButton, SaveAsChoices, fileLabels } from "./SaveAs";

const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
const withClient = (el: ReturnType<typeof createElement>) => renderToStaticMarkup(createElement(QueryClientProvider, { client: new QueryClient() }, el));

describe("SaveAsButton", () => {
  it("shows a labelled Save as button on a task and an icon in the chat header", () => {
    const task = withClient(createElement(SaveAsButton, { target: { kind: "task", taskId: "t1" }, name: "Quarterly report" }));
    expect(text(task)).toContain("Save as…");
    expect(task).toContain('title="Save this task as a file"');
    const chat = withClient(createElement(SaveAsButton, { target: { kind: "conversation", employeeId: "e1" }, name: "Mia", compact: true }));
    expect(chat).toContain('aria-label="Save this conversation as a file"');
    // The dialog opens on click; nothing is asked before that.
    expect(chat).not.toContain("<dialog");
  });
});

describe("SaveAsChoices", () => {
  const render = (busy: "markdown" | "html" | null = null) => renderToStaticMarkup(createElement(SaveAsChoices, { intro: "Save your conversation with Mia.", busy, onPick: () => {} }));

  it("offers Markdown and a web page, says what is left out, and asks for no path", () => {
    const out = text(render());
    for (const part of ["Save your conversation with Mia.", "Markdown (.md)", "Web page (.html)", "Nothing in it runs or loads from the internet", "[redacted]", "only where it is known", "unknown"]) expect(out).toContain(part);
    expect(render()).not.toContain("<input");
  });

  it("keeps the other choice disabled while one is saving", () => {
    const out = render("html");
    expect(out.match(/disabled=""/g)?.length).toBe(2);
    expect(out).toContain('aria-busy="true"');
  });
});

describe("fileLabels", () => {
  beforeEach(() => setLocale("en"));


  it("heads the file in the app's language, every label filled", async () => {
    const en = fileLabels();
    expect(en.language).toBe("en");
    expect(en.participants).toBe("Who took part");
    expect(en.unknown).toBe("unknown");
    await setLocale("pl");
    const pl = fileLabels();
    expect(pl.language).toBe("pl");
    expect(pl.steps).toBe("Kroki");
    for (const [key, value] of Object.entries(pl)) {
      expect(value, key).not.toBe("");
      expect(value, key).not.toMatch(/^saveAs\./);
    }
  });

  it("has every file label in all eight languages", async () => {
    for (const { code } of LOCALES) {
      await loadLocale(code);
      const messages = messagesOf(code);
      for (const key of ["file.participants", "file.unknown", "file.redactedNote", "privacy"]) expect(messages.get(`saveAs.${key}`), `${code} ${key}`).toBeTruthy();
    }
  });
});

describe("saveAsApi", () => {
  beforeEach(() => invoke.mockReset());

  it("sends the target, format, labels and time zone, and never a path", async () => {
    invoke.mockResolvedValue({ name: "Mia.md" });
    const labels = fileLabels();
    await expect(saveAsApi.save({ kind: "conversation", employeeId: "e1" }, "markdown", labels, 60)).resolves.toEqual({ name: "Mia.md" });
    expect(invoke).toHaveBeenLastCalledWith("save_as_conversation", { employeeId: "e1", format: "markdown", labels, offsetMinutes: 60 });
    invoke.mockResolvedValue(null);
    await expect(saveAsApi.save({ kind: "task", taskId: "t1" }, "html", labels, -300)).resolves.toBeNull();
    expect(invoke).toHaveBeenLastCalledWith("save_as_task", { taskId: "t1", format: "html", labels, offsetMinutes: -300 });
    for (const [, args] of invoke.mock.calls) expect(JSON.stringify(args)).not.toMatch(/path/i);
  });

  it("gives the offset east of UTC", () => {
    const at = new Date("2026-12-21T12:00:00Z");
    expect(utcOffsetMinutes(at)).toBe(-at.getTimezoneOffset());
  });
});

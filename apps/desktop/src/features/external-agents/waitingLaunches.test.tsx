import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import type { Task } from "@/lib/api";
import type { ExtApproval } from "@/lib/api-ext-agents";
import { invalidationsFor } from "@/lib/events";
import { backendText } from "@/lib/backendText";
import { LOCALES, setLocale } from "@/lib/i18n";
import { LaunchQuestion, RefusedLaunches } from "./LaunchQuestions";
import { LAUNCH_QUESTIONS_KEY, launchKind, launchWarnings, questionsOf } from "./waitingLaunches";

afterEach(() => void setLocale("en"));

const FIRST = 'First use of external agent "Claude Code (your subscription)" (claude). It runs the vendor\'s own CLI.';
const question = (over: Partial<ExtApproval> = {}): ExtApproval => ({ id: "q1", company_id: "c1", spec_id: "claude-code", scope: "spec", launch_ref: "", employee_id: "e1", state: "pending", reason: FIRST, created_at: "2026-12-21T10:00:00Z", ...over });
const task = (message: string | null, over: Partial<Task> = {}) => ({ company: "c1", status: "waiting", status_reason: message === null ? null : { message }, ...over }) as Task;
const waits = `Waiting for a person to approve running claude-code: ${FIRST}`;

describe("the question before an AI app starts", () => {
  it("is found for the task that waits for it, and for no other", () => {
    const asked = [question()];
    expect(questionsOf(task(waits), asked)).toHaveLength(1);
    expect(questionsOf(task(waits, { company: "c2" }), asked)).toHaveLength(0);
    expect(questionsOf(task(waits, { status: "blocked" }), asked)).toHaveLength(0);
    expect(questionsOf(task("Waiting for a person to approve `fs_write`"), asked)).toHaveLength(0);
    expect(questionsOf(task(null), asked)).toHaveLength(0);
    // The same app also asks about answering in chat: not what this task waits for.
    expect(questionsOf(task(waits), [question({ reason: "Let employees of this company who work" })])).toHaveLength(0);
  });

  it("says what a yes means", () => {
    expect(launchKind(question())).toBe("first");
    expect(launchKind(question({ scope: "launch", launch_ref: "t1" }))).toBe("once");
    expect(launchKind(question({ reason: "Let employees of this company who work through it answer in chat." }))).toBe("chat");
  });

  it("is asked in every language, with both answers and the English behind a button", async () => {
    for (const l of LOCALES) {
      await setLocale(l.code);
      const html = renderToStaticMarkup(<LaunchQuestion question={question()} name="Ada" company="Acme" app="Claude Code" onAnswer={() => undefined} busy={null} />);
      expect(html).toContain("Ada");
      expect(html).toContain("Acme");
      expect(html).not.toMatch(/First use of|\{\w+\}/);
      expect(html.match(/<button/g)).toHaveLength(3);
      expect(backendText(waits).key).toBe("wait.approveApp");
    }
  });

  it("shows the warnings in the question itself, in every language", async () => {
    const reason = `First use of external agent "Mine" (mine.exe). It runs the vendor's own CLI. The CLI's own tools (file edits, commands) run outside AmericanAI's per-tool approvals. WARNING: This is not a known vendor CLI: its arguments are checked. WARNING: In API-key mode the key is in the CLI's environment. The CLI's own shell tools inherit it.`;
    expect(launchWarnings(question({ reason }))).toEqual(["launchOutside", "launchUnknown", "keyExposure"]);
    const limited = "First use. It may read and change files in the task's folder only. Commands are switched off.";
    expect(launchWarnings(question({ reason: limited }))).toEqual(["launchLimited"]);
    // A single start's question says none of it: the app as it is set up does.
    const app = { file_work: "own_rules" as const, warnings: ["This is not a known vendor CLI: its arguments"] };
    expect(launchWarnings(question({ scope: "launch", reason: "Run it once" }), app)).toEqual(["launchOutside", "launchUnknown"]);
    for (const l of LOCALES) {
      await setLocale(l.code);
      const html = renderToStaticMarkup(<LaunchQuestion question={question({ reason })} name="Ada" company="Acme" app="Mine" onAnswer={() => undefined} busy={null} />);
      expect(html.match(/<p/g)).toHaveLength(4);
      expect(html).not.toMatch(/WARNING|vendor CLI/);
    }
  });

  it("offers a way back after a no", () => {
    const show = (refused: ExtApproval[]) =>
      renderToStaticMarkup(
        <QueryClientProvider client={new QueryClient()}>
          <RefusedLaunches refused={refused} />
        </QueryClientProvider>,
      );
    expect(show([question({ state: "rejected" })])).toContain("Ask me again");
    expect(show([])).toBe("");
  });

  it("is read again when work ends, as other approvals are", () => {
    const keys = invalidationsFor({ kind: "task_updated" }).map((k) => k[0]);
    expect(keys).toContain(LAUNCH_QUESTIONS_KEY[0]);
  });

  it("translates why work that goes round is held", () => {
    // aai-app work.rs GOES_ROUND
    expect(backendText("it was started again several times and each time came back to wait for an approval without doing anything, so it is not started by itself any more").key).toBe("start.goesRound");
  });
});

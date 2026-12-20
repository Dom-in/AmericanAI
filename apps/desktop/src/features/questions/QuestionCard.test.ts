/** Rendering and logic tests for question cards (static markup, no DOM). */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke, isTauri: () => true, Channel: class {} }));

import { QUESTIONS_KEY, questionsApi, type QuestionView } from "@/lib/api-questions";
import { queryKeys } from "@/lib/events";
import type { Person } from "@/features/chat/people";
import { LiveWork } from "@/features/chat/WorkLines";
import { QuestionCard } from "./QuestionCard";
import { answerFrom, filterQuestions } from "./logic";

const QUESTION: QuestionView = {
  id: "q1",
  company_id: "c",
  employee_id: "e1",
  task_id: "t1",
  run_id: "r1",
  question: "Which name should the product have?",
  details: "It goes on the website.",
  choices: [
    { label: "Harbor", detail: "Short and calm" },
    { label: "Northwind", detail: null },
  ],
  recommended: 1,
  recommended_reason: "It is free to use.",
  asked_at: "2026-12-20T10:00:00Z",
  status: "open",
  answer_choice: null,
  answer_text: null,
  answered_by: null,
  answered_at: null,
  employee_name: "Ada",
  employee_title: "Designer",
  company_name: "Studio",
  task_title: "Name the product",
};

const render = (props: { hideTask?: boolean; busy?: boolean } = {}) =>
  renderToStaticMarkup(createElement(MemoryRouter, null, createElement(QuestionCard, { question: QUESTION, onAnswer: () => {}, ...props })));
const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

describe("QuestionCard", () => {
  it("shows who asks, the choices, the recommended one with its reason, and the wait", () => {
    const out = text(render());
    for (const part of ["Ada asks", "Name the product", "Waiting since", "Which name should the product have?", "It goes on the website.", "Harbor", "Short and calm", "Northwind", "Recommended", "Why: It is free to use.", "Something else", "Send answer", "You decide"]) expect(out).toContain(part);
    expect(out.indexOf("Recommended")).toBeGreaterThan(out.indexOf("Northwind"));
  });

  it("says an answer allows no action, and offers no approval", () => {
    const out = text(render());
    expect(out).toContain("It does not allow any action");
    expect(out).not.toMatch(/approve/i);
  });

  it("starts on the recommended choice and is a labelled radio group", () => {
    const html = render();
    const radios = html.match(/<input type="radio"[^>]*>/g) ?? [];
    expect(radios).toHaveLength(3);
    expect(radios.map((r) => r.includes("checked"))).toEqual([false, true, false]);
    expect(html).toMatch(/role="radiogroup" aria-labelledby="/);
  });

  it("leaves the task link out where it is already on the task", () => {
    expect(render()).toContain('href="/tasks/t1"');
    expect(render({ hideTask: true })).not.toContain('href="/tasks/t1"');
  });
});

describe("answerFrom", () => {
  it("sends the picked choice, or the owner's words once there are some", () => {
    expect(answerFrom(0, "ignored")).toEqual({ kind: "choice", index: 0 });
    expect(answerFrom("own", "  Call it Blue ")).toEqual({ kind: "text", text: "Call it Blue" });
    expect(answerFrom("own", "   ")).toBeNull();
    expect(answerFrom("own", "x".repeat(4001))).toBeNull();
  });
});

describe("filterQuestions", () => {
  const other = { ...QUESTION, id: "q2", employee_id: "e2", task_id: "t2" };
  it("keeps one employee's or one task's questions", () => {
    const ids = (f: Parameters<typeof filterQuestions>[1]) => filterQuestions([QUESTION, other], f).map((q) => q.id);
    expect(ids({})).toEqual(["q1", "q2"]);
    expect(ids({ employeeId: "e2" })).toEqual(["q2"]);
    expect(ids({ taskId: "t1" })).toEqual(["q1"]);
    expect(ids({ employeeId: "e2", taskId: "t1" })).toEqual([]);
  });
});

describe("question commands", () => {
  beforeEach(() => invoke.mockReset().mockResolvedValue([]));
  it("send the argument names the Rust commands take", async () => {
    await questionsApi.open();
    expect(invoke).toHaveBeenLastCalledWith("questions_open", { company: null });
    const answer = { kind: "leave_to_employee" } as const;
    await questionsApi.answer("q1", answer);
    expect(invoke).toHaveBeenLastCalledWith("question_answer", { id: "q1", answer });
  });
});

describe("in the chat with the employee", () => {
  const chat = (presence: "waiting_for_you" | "working", questions: QuestionView[]) => {
    const client = new QueryClient();
    client.setQueryData(QUESTIONS_KEY, questions);
    client.setQueryData(queryKeys.reviewInbox("c"), { items: [] });
    const person = { employee_id: "e1", name: "Ada", companyId: "c", activity: { presence, reason: "waiting for your answer: Which name?", run_id: "r1", task_id: "t1" } } as unknown as Person;
    return text(renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(MemoryRouter, null, createElement(LiveWork, { person, detail: undefined })))));
  };

  it("shows the card where they wait, instead of a second line saying so", () => {
    const out = chat("waiting_for_you", [QUESTION]);
    expect(out).toContain("Which name should the product have?");
    expect(out).toContain("Send answer");
    expect(out).not.toContain("waiting for your answer:");
  });

  it("shows nobody else's question, and none while they work", () => {
    expect(chat("waiting_for_you", [{ ...QUESTION, employee_id: "e2" }])).not.toContain("Send answer");
    expect(chat("working", [QUESTION])).not.toContain("Send answer");
  });
});

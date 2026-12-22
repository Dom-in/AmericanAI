/** A held action of someone who is retired or suspended: only "Deny", with the reason. */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(() => new Promise(() => {})), isTauri: () => true, Channel: class {} }));

import type { ApprovalView } from "@/lib/api";
import { backendText } from "@/lib/backendText";
import { LOCALES, setLocale } from "@/lib/i18n";
import { ApprovalCard } from "./ApprovalCard";

afterEach(() => void setLocale("en"));

const show = (left: ApprovalView["left"]) => {
  const view = {
    request: { id: "a1", tool: "fs.write", summary: "Write notes.md", risk: "medium", effect: "write", arguments: { path: "notes.md" }, employee_id: "e1", task_id: "t1", workspace_root: "", status: "pending", created_at: "2026-12-21T10:00:00Z" },
    employee_name: "Ada",
    employee_title: "Writer",
    task_title: "Notes",
    company_name: "Studio",
    policy: "always_ask",
    left,
  } as unknown as ApprovalView;
  return renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <ApprovalCard view={view} onStep={() => {}} />
      </MemoryRouter>
    </QueryClientProvider>,
  );
};

describe("a held action of someone who left", () => {
  it("offers only Deny and says why", () => {
    for (const [left, word] of [["task_employee_retired", "retired"], ["task_employee_suspended", "suspended"]] as const) {
      const html = show(left);
      expect(html).toContain(`Ada is ${word}`);
      expect(html).toContain("You can only deny it.");
      expect(html).toContain("Deny</");
      expect(html).not.toContain("Allow once");
      expect(html).not.toContain("Alt+A");
    }
  });

  it("offers both answers while the employee is here", () => {
    const html = show(null);
    expect(html).toContain("Deny</");
    expect(html).toContain("Allow once");
    expect(html).toContain("Alt+A");
    expect(html).not.toContain("You can only deny it.");
  });

  it("translates the backend's refusal in every language", async () => {
    // The sentences of aai-app left_assignee.rs, with the prefix of a conflict.
    for (const word of ["retired", "suspended"]) {
      for (const l of LOCALES) {
        await setLocale(l.code);
        const shown = backendText(`conflict: Ada Lee is ${word}, so this action cannot run; deny it`);
        expect(shown.key, l.code).toBe(`deny.${word}`);
        expect(shown.text).toContain("Ada Lee");
        expect(shown.text).not.toMatch(/cannot run; deny it|\{name\}/);
      }
    }
  });
});

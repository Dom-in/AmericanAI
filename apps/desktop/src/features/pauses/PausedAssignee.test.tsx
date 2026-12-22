import { renderToStaticMarkup } from "react-dom/server";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";
import type { PauseRecord, PauseScope } from "@/lib/api-pauses";
import { backendText } from "@/lib/backendText";
import { LOCALES, setLocale } from "@/lib/i18n";
import { PausedAssigneeNote } from "./PausedAssignee";

afterEach(() => void setLocale("en"));

const by = { user_id: "u", session_id: "s" };
const names = { company: "Acme", departments: new Map([["d1", "Sales"]]) };

function show(scope: PauseScope, found = true) {
  const hold = { pause_id: "p", scope, reason: "holiday", since: "2026-12-21T10:00:00Z", by };
  const active: PauseRecord = { id: "p", company_id: "c1", scope, reason: "holiday", paused_by: by, paused_at: hold.since, resumed_by: null, resumed_at: null, resume_note: "" };
  return renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <PausedAssigneeNote employee={{ id: "e1", name: "Ada" }} hold={hold} names={names} active={found ? active : null} />
    </QueryClientProvider>,
  );
}

describe("a task whose employee is paused", () => {
  it("says who is paused and why, with the button that resumes", () => {
    const html = show({ kind: "employee", id: "e1" });
    expect(html).toContain("Ada is paused");
    expect(html).toContain("Paused because: holiday");
    expect(html).toContain("Resume");
  });

  it("names the department or company that is paused", () => {
    expect(show({ kind: "department", id: "d1" })).toContain("Department: Sales");
    expect(show({ kind: "company", id: "c1" })).toContain("Company: Acme");
  });

  it("offers no button until the pause itself is loaded", () => {
    expect(show({ kind: "employee", id: "e1" }, false)).not.toContain("<button");
  });

  it("translates the backend's refusal in every language", async () => {
    // aai-app safety/pauses.rs and aai-workforce pause.rs
    for (const scope of ["employee", "department", "company"]) {
      for (const raw of [`conflict: work on "Write: a "short" report" is held: ${scope} paused by the owner: a holiday`, `Held by an owner pause: ${scope} paused by the owner: a holiday`]) {
        for (const l of LOCALES) {
          await setLocale(l.code);
          const shown = backendText(raw);
          expect(shown.key, l.code).toBe(`pause.${scope}`);
          expect(shown.text).toContain("a holiday");
          expect(shown.text).not.toMatch(/by the owner|\{reason\}/);
        }
      }
    }
  });
});

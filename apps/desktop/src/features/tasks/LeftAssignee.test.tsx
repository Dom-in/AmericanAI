import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { backendText } from "@/lib/backendText";
import { LOCALES, setLocale } from "@/lib/i18n";
import { LeftAssignee } from "./LeftAssignee";

afterEach(() => void setLocale("en"));

const show = (code: "task_employee_retired" | "task_employee_suspended", canGive = true) =>
  renderToStaticMarkup(
    <MemoryRouter>
      <LeftAssignee code={code} name="Ada" id="e1" canGive={canGive}>
        <i>form</i>
      </LeftAssignee>
    </MemoryRouter>,
  );

describe("a task whose employee left", () => {
  it("says why it does not start and offers both ways on", () => {
    const html = show("task_employee_retired");
    expect(html).toContain("Ada is retired");
    expect(html).toContain("Assign someone else");
    expect(html).toContain('href="/employees/e1"');
    expect(html).toContain("Bring them back");
    expect(html).not.toContain("form");
    expect(show("task_employee_suspended")).toContain("Ada is suspended");
  });

  it("offers no reassignment while a decision is still open", () => {
    const html = show("task_employee_retired", false);
    expect(html).not.toContain("Assign someone else");
    expect(html).toContain("Bring them back");
  });

  it("translates the backend's refusal in every language", async () => {
    // The sentences of aai-app left_assignee.rs, with the prefix of a conflict.
    for (const word of ["retired", "suspended"]) {
      const raw = `conflict: Ada Lee is ${word} and cannot start work; assign someone else or bring them back`;
      for (const l of LOCALES) {
        await setLocale(l.code);
        const shown = backendText(raw);
        expect(shown.key, l.code).toBe(`start.${word}`);
        expect(shown.text).toContain("Ada Lee");
        expect(shown.text).not.toMatch(/cannot start work|\{name\}/);
      }
    }
  });
});

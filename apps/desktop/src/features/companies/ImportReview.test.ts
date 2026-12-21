/** Static-render tests (vitest runs without a DOM). */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { ImportPlan } from "@/lib/api-bundle";
import { actionText, canLeaveOut, ImportReview } from "./ImportReview";

const WARNING = "Each employee's instructions, responsibilities, style and traits come from the bundle as written and become that employee's own instructions. Read them below before importing.";

const plan: ImportPlan = {
  company_name: "Acme",
  items: [
    { key: "company", kind: "company", label: "Acme", action: { action: "create" } },
    { key: "e1", kind: "employee", label: "Ada", action: { action: "create_offline" } },
    { key: "w1", kind: "automation", label: "Nightly report", action: { action: "create_paused" } },
    { key: "m1", kind: "mcp_server", label: "Files", action: { action: "skip", reason: "left out by the owner" } },
    { key: "k1", kind: "document", label: "Prices", action: { action: "create" } },
  ],
  permission_changes: [{ id: "company.approval_policy", subject: "company", subject_label: "Acme", setting: "Approval policy", requested: "allow within limits", default: "ask for high risk", accepted: false }],
  warnings: [WARNING],
  employee_instructions: [
    {
      key: "e1",
      name: "Ada",
      title: "Engineer",
      origin: "bundle",
      description: "Line one\n<script>alert(1)</script> **not bold** [link](https://evil.test)",
      responsibilities: ["Ship <b>code</b>"],
      communication_style: "",
      traits: [],
    },
  ],
  integrity_verified: false,
  excluded: ["m1"],
};

const render = (p: ImportPlan, onLeaveOut?: (key: string) => void) => renderToStaticMarkup(createElement(ImportReview, { plan: p, onLeaveOut }));

describe("ImportReview", () => {
  it("labels employee instructions as untrusted text from the file", () => {
    const html = render(plan);
    expect(html).toContain("From the imported file, review before approving");
    expect(html).toContain("Ada");
    expect(html).toContain("Engineer");
  });

  it("shows instruction text as plain text, never as HTML or Markdown", () => {
    const html = render(plan);
    expect(html).not.toContain("<script>");
    expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(html).toContain("**not bold**");
    expect(html).toContain("[link](https://evil.test)");
    expect(html).not.toContain('href="https://evil.test"');
    expect(html).not.toContain("<strong>not bold</strong>");
    expect(html).toContain("Ship &lt;b&gt;code&lt;/b&gt;");
    // Empty fields say so instead of disappearing.
    expect(html).toContain("(empty)");
  });

  it("shows the backend's warnings and the missing integrity check", () => {
    const html = render(plan).replace(/&#x27;/g, "'");
    expect(html).toContain(WARNING);
    expect(html).toContain("The file has no integrity check");
    expect(render({ ...plan, integrity_verified: true })).toContain("The file&#x27;s integrity check passed.");
  });

  it("lists looser permissions as not applied unless accepted one by one", () => {
    const html = render(plan);
    expect(html).toContain("None of these is applied unless you accept it.");
    expect(html).toContain("Acme, Approval policy: asks for allow within limits, keeps ask for high risk");
    expect(html).not.toContain(">Accept<");
    const offered = renderToStaticMarkup(createElement(ImportReview, { plan, onAccept: () => {} }));
    expect(offered.match(/>Accept</g)?.length).toBe(1);
    expect(offered).toContain('aria-label="Accept Approval policy for Acme"');
    const accepted = { ...plan, permission_changes: plan.permission_changes.map((c) => ({ ...c, accepted: true })) };
    const done = renderToStaticMarkup(createElement(ImportReview, { plan: accepted, onAccept: () => {} }));
    expect(done).toContain("Accepted, applied on import");
    expect(done).not.toContain(">Accept<");
  });

  it("offers Leave out only for included automations, MCP servers and documents", () => {
    expect(plan.items.map(canLeaveOut)).toEqual([false, false, true, false, true]);
    const html = render(plan, () => {});
    expect(html.match(/>Leave out</g)?.length).toBe(2);
    expect(html).toContain('aria-label="Leave out Nightly report"');
    expect(render(plan)).not.toContain(">Leave out<");
    expect(actionText({ action: "skip", reason: "left out by the owner" })).toBe("Not imported: left out by the owner");
    expect(actionText({ action: "create_unapproved" })).toBe("Created disabled, needs your approval");
  });
});

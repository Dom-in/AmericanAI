/**
 * Rendering tests. The project runs vitest in a node environment without a DOM
 * library, so these render to static markup and inspect it; behaviour is
 * covered through the pure functions in logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { PrereqDialog, PrereqPopup, type PrereqDialogActions, type PrereqDialogProps } from "./PrereqPopup";
import type { Phase } from "./logic";
import { ASSIGNEES, NODE_NO_WINGET, REQUEST, RUST, pendingApi, status } from "./fixtures.test-data";
import type { MissingPrereq } from "./types";

const noop = () => {};
const ACTIONS: PrereqDialogActions = {
  close: noop,
  remindLater: noop,
  download: noop,
  openPage: noop,
  retryAssignees: noop,
  setAssignee: noop,
  setAcceptLicence: noop,
  confirm: noop,
  tryAgain: noop,
  toggleDetails: noop,
};

function render(phase: Phase, over: Partial<PrereqDialogProps> & { prereq?: MissingPrereq; total?: number } = {}) {
  const { prereq = RUST, total = 1, ...rest } = over;
  return renderToStaticMarkup(
    createElement(PrereqDialog, {
      view: { prereq, phase, position: 1, total },
      assignees: ASSIGNEES,
      assignee: { kind: "boss" },
      acceptLicence: false,
      showDetails: false,
      actions: ACTIONS,
      ...rest,
    }),
  );
}

const text = (html: string) => html.replace(/<[^>]+>/g, "").replace(/&#x27;/g, "'");

/** The opening tag of the button whose visible text is `label`. */
function buttonTag(html: string, label: string): string {
  const buttons = html.match(/<button[^>]*>(?:(?!<\/button>).)*<\/button>/gs) ?? [];
  const found = buttons.find((b) => text(b) === label);
  if (!found) throw new Error(`No button "${label}"`);
  return found.slice(0, found.indexOf(">") + 1);
}

const tracking = (s: ReturnType<typeof status> | null): Phase => ({ kind: "tracking", request: REQUEST, status: s, pollErrors: 0 });

describe("PrereqPopup", () => {
  it("shows nothing until the adapter answers", () => {
    expect(renderToStaticMarkup(createElement(PrereqPopup, { api: pendingApi }))).toBe("");
  });
});

describe("PrereqDialog", () => {
  it("asks with what is missing, why, and exactly what will run", () => {
    const html = render({ kind: "ask" });
    const t = text(html);
    expect(t).toContain("You're missing Rust");
    expect(t).toContain("Needed because AmericasM's checks use cargo.");
    expect(t).toContain("Rustlang.Rustup");
    expect(t).toContain("Rust Foundation");
    expect(t).toContain("winget install --id Rustlang.Rustup -e --source winget");
    expect(t).toContain("winget-pkgs/tree/master/manifests/r/Rustlang/Rustup");
    expect(buttonTag(html, "Download")).toContain("data-autofocus");
    buttonTag(html, "Cancel");
    buttonTag(html, "Remind me later");
    expect(html).not.toContain("Open download page");
  });

  it("is labelled by its title and described by the reason", () => {
    const html = render({ kind: "ask" });
    const labelledBy = html.match(/<dialog[^>]*aria-labelledby="([^"]+)"/)?.[1];
    const describedBy = html.match(/<dialog[^>]*aria-describedby="([^"]+)"/)?.[1];
    expect(html).toContain(`id="${labelledBy}">You&#x27;re missing Rust</h2>`);
    expect(html).toMatch(new RegExp(`id="${describedBy}">Needed because`));
    // The header X has its own name, distinct from the footer's Cancel.
    expect(html).toContain('aria-label="Close dialog"');
    expect(html).not.toContain('aria-label="Cancel"');
    buttonTag(html, "Cancel");
  });

  it("offers the official download page instead when winget is unavailable", () => {
    const html = render({ kind: "ask" }, { prereq: NODE_NO_WINGET });
    expect(buttonTag(html, "Open download page")).toContain("data-autofocus");
    expect(html).not.toMatch(/>Download</);
    expect(text(html)).toContain("nothing is downloaded automatically");
    expect(text(html)).toContain("https://nodejs.org/en/download");
    expect(text(html)).not.toContain("winget install --id OpenJS");
  });

  it("offers only Cancel when there is no way to install", () => {
    const html = render({ kind: "ask" }, { prereq: { ...NODE_NO_WINGET, fallback_url: null } });
    expect(html).not.toContain("Open download page");
    expect(buttonTag(html, "Cancel")).toContain("data-autofocus");
    expect(text(html)).toContain("Install Node.js yourself");
  });

  it("counts the queue when several tools are missing", () => {
    expect(text(render({ kind: "ask" }, { total: 3 }))).toContain("Missing tool 1 of 3");
    expect(text(render({ kind: "ask" }))).not.toContain("Missing tool");
  });

  it("lets the owner pick the boss (default) or an employee, with an optional licence tick and the admin note", () => {
    const html = render({ kind: "choose", error: null });
    expect(html).toMatch(/<option value="boss" selected="">Company boss: Ada \(default\)<\/option>/);
    expect(html).toContain('<option value="employee:e-dev">Linus, Engineer</option>');
    expect(html).toMatch(/<option value="employee:e-res" disabled="">Grace, Researcher \(cannot install: workspace only\)<\/option>/);
    expect(html).not.toContain('value="employee:e-boss"');
    expect(html).toMatch(/<input type="checkbox"[^>]*>/);
    expect(html).not.toMatch(/<input type="checkbox"[^>]*checked/);
    expect(text(html)).toContain("I accept the licence terms");
    expect(text(html)).toContain("Windows may ask for administrator permission");
    expect(buttonTag(html, "Ask Ada to install it")).not.toContain("disabled");
    expect(html).toMatch(/<select[^>]*data-autofocus/);
  });

  it("shows the longer command once the licence is accepted", () => {
    expect(text(render({ kind: "choose", error: null }))).not.toContain("--accept-package-agreements");
    expect(text(render({ kind: "choose", error: null }, { acceptLicence: true }))).toContain("winget install --id Rustlang.Rustup -e --source winget --accept-package-agreements --accept-source-agreements");
  });

  it("blocks confirming for an employee who cannot install", () => {
    const html = render({ kind: "choose", error: null }, { assignee: { kind: "employee", employee_id: "e-res" } });
    expect(buttonTag(html, "Ask Grace to install it")).toContain("disabled");
    expect(text(html)).toContain("Grace cannot install software: workspace only");
    // The blocker is tied to the select and marks it invalid.
    const select = html.match(/<select[^>]*>/)![0];
    expect(select).toContain('aria-invalid="true"');
    const errorId = html.match(/<p class="field-error" id="([^"]+)" aria-live="polite">Grace cannot install/)![1]!;
    expect(select).toMatch(new RegExp(`aria-describedby="[^"]*${errorId}[^"]*"`));
  });

  it("shows a failed request and a failed employee list", () => {
    const html = render({ kind: "choose", error: "The request was not sent: offline" }, { assignees: null, assigneesError: new Error("db locked") });
    expect(text(html)).toContain("The request was not sent: offline");
    expect(text(html)).toContain("Could not load the employees: db locked");
    expect(text(html)).toContain("Company boss (default)");
    buttonTag(html, "Try again");
  });

  it("waits for the backend's first update without claiming anything", () => {
    const html = render(tracking(null), { assignees: ASSIGNEES });
    const t = text(html);
    expect(t).toContain("Installing Rust");
    expect(t).toContain("Request sent to Linus. Waiting for the first update.");
    expect(t).not.toMatch(/is installed/);
    expect(buttonTag(html, "Hide")).toContain("data-autofocus");
    expect(html).not.toContain("Remind me later");
    expect(html).toMatch(/role="status" aria-live="polite"/);
    expect(html).toMatch(/role="status" aria-live="polite" aria-atomic="true">Requested: Request sent to Linus\. Waiting for the first update\.</);
  });

  it("keeps one live region in every phase, empty until there is news", () => {
    for (const phase of [{ kind: "ask" }, { kind: "choose", error: null }, { kind: "sending" }] as Phase[]) {
      expect(render(phase).match(/role="status"/g)).toHaveLength(1);
    }
    expect(render({ kind: "ask" })).toMatch(/role="status" aria-live="polite" aria-atomic="true"><\/div>/);
    expect(render({ kind: "sending" })).toMatch(/aria-atomic="true">Sending the request to /);
    expect(render({ kind: "ask" }, { notice: "Opened." })).toMatch(/aria-atomic="true">Opened\.</);
  });

  it("shows installing, then installed with the version", () => {
    expect(text(render(tracking(status({ state: "installing" }))))).toContain("Linus is installing Rust.");
    const done = render(tracking(status({ state: "installed", version: "1.84.0" })));
    expect(text(done)).toContain("Rust is installed");
    expect(text(done)).toContain("Rust 1.84.0 is installed.");
    expect(buttonTag(done, "Close")).toContain("btn-primary");
    expect(done).not.toContain("spin");
  });

  it("shows a failure with its error and a Show details toggle", () => {
    const failed = status({ state: "failed", error: "exit code 1603", details: "Installer log line 1\nline 2" });
    const closed = render(tracking(failed));
    expect(text(closed)).toContain("Rust was not installed: exit code 1603");
    expect(buttonTag(closed, "Show details")).toContain('aria-expanded="false"');
    expect(closed).not.toContain("Installer log line 1");
    expect(buttonTag(closed, "Try again")).toContain("data-autofocus");
    const open = render(tracking(failed), { showDetails: true });
    expect(buttonTag(open, "Hide details")).toContain('aria-expanded="true"');
    expect(open).toContain("Installer log line 1");
  });

  it("tells the owner when status polls fail, without changing the state", () => {
    const html = render({ kind: "tracking", request: REQUEST, status: status({ state: "installing" }), pollErrors: 2 });
    expect(text(html)).toContain("Could not get the latest status. Trying again.");
    expect(text(html)).toContain("Linus is installing Rust.");
    expect(html).toMatch(/aria-atomic="true">[^<]*Could not get the latest status\. Trying again\.</);
  });
});

describe("PrereqDialog in Polish", () => {
  afterEach(() => setLocale("en"));

  it("translates each phase with no missing keys", async () => {
    const phases: Phase[] = [{ kind: "ask" }, { kind: "choose", error: null }, { kind: "sending" }];
    for (const phase of phases) {
      const en = render(phase);
      await setLocale("pl");
      const pl = render(phase);
      await setLocale("en");
      expect(pl).not.toEqual(en);
      expect(pl).not.toMatch(/prereqPopup\.\w/);
    }
    await setLocale("pl");
    expect(render({ kind: "ask" })).toContain("Brakuje ci: ");
  });
});

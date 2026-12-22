import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { HelperApp, HelperJob } from "@/lib/api-helper-apps";
import { HelperAppCardView } from "./HelperAppCard";
import { HelperAppRow } from "./HelperAppUpdates";
import { HelperUpdateBannerView, UpdatingBanner } from "./HelperUpdateBanner";
import { bannerApps, saveLater, updateAll, type UpdateAllState } from "./logic";

const base: HelperApp = {
  id: "claude-code",
  name: "Claude Code",
  publisher: "Anthropic",
  package: "Anthropic.ClaudeCode",
  download_host: "downloads.claude.ai",
  official_url: "https://code.claude.com/docs/en/setup",
  terms_url: "https://code.claude.com/docs/en/legal-and-compliance",
  left_out: [],
  may_ask_admin: false,
  signer: null,
  winget_available: true,
  installed: null,
  update: { state: "unknown", problem: null },
  offer: { action: "install", scope: "user", command: "winget install --id Anthropic.ClaudeCode", consent: "c" },
  job: null,
};
const job: HelperJob = { id: "j", app_id: "claude-code", action: "install", scope: "user", state: "running", version: null, failure: null, details: null, started_at: "2026-12-20T10:00:00Z", finished_at: null };
const at = "2026-12-20T10:00:00Z";
const installed: HelperApp = { ...base, offer: null, installed: { version: "2.1.350", path: "C:/x/claude.exe", via: "winget", update_route: "here", problem: null } };
const outdated: HelperApp = { ...installed, update: { state: "available", from: "2.1.350", to: "2.1.351", checked_at: at }, offer: { action: "update", scope: "user", command: "winget upgrade", consent: "u" } };

const none = () => {};
const card = (app: HelperApp, error: unknown = null) => renderToStaticMarkup(createElement(HelperAppCardView, { app, busy: false, error, onStart: none, onCancel: none, onOpenPage: none, onLookAgain: none }));
const git: HelperApp = {
  ...outdated,
  id: "git",
  name: "Git",
  publisher: "The Git Development Community",
  signer: "Johannes Schindelin",
  installed: { version: "2.55.0", path: "C:/Program Files/Git/cmd/git.exe", via: "all_users", update_route: "here_asking_windows", problem: null },
  update: { state: "available", from: "2.55.0", to: "2.56.1.2", checked_at: at },
  offer: { action: "update", scope: "everyone", command: "winget upgrade --scope machine", consent: "g" },
};
const gitJob: HelperJob = { ...job, app_id: "git", action: "update", scope: "everyone" };
const row = (app: HelperApp, more: { blocked?: boolean; waiting?: boolean } = {}) => renderToStaticMarkup(createElement(HelperAppRow, { app, ...more, busy: false, error: null, onUpdate: none, onCancel: none, onOpenPage: none }));

describe("the card", () => {
  it("says what, who, from where, the terms and the exact command before the click", () => {
    const html = card(base);
    for (const text of ["Claude Code", "Anthropic", "downloads.claude.ai", "you accept the terms", "never uses administrator rights", "Download and install", "winget install --id Anthropic.ClaudeCode", "checksum"]) expect(html).toContain(text);
  });
  it("warns about what the installer may ask and what is left out", () => {
    expect(card(base)).not.toContain("administrator permission");
    expect(card({ ...base, may_ask_admin: true })).toContain("administrator permission");
    expect(card({ ...base, left_out: ["ripgrep", "X"] })).toContain("ripgrep and X");
  });
  it("offers only the publisher's page without winget", () => {
    const html = card({ ...base, offer: null, winget_available: false });
    expect(html).not.toContain("Download and install");
    expect(html).toContain("Publisher&#x27;s page");
  });
  it("shows no made-up progress while it runs, and a stop button", () => {
    const html = card({ ...base, offer: null, job });
    expect(html).toContain("Downloading and installing Claude Code");
    expect(html).not.toContain("%");
    expect(html).toContain("Stop");
    expect(html).not.toContain("Download and install<");
  });
  it("names the reason of a failure and lets the owner try again", () => {
    const html = card({ ...base, job: { ...job, state: "failed", failure: "checksum_mismatch", details: "it exited with 1" } });
    expect(html).toContain("did not match its checksum");
    expect(html).toContain("it exited with 1");
    expect(html).toContain("Download and install");
  });
  it("has no button once it is installed and no update is known", () => {
    const html = card({ ...installed, job: { ...job, state: "done", version: "2.1.350" } });
    expect(html).toContain("Claude Code 2.1.350 is ready");
    expect(html).not.toContain("<button");
  });
});

describe("the update row", () => {
  it("shows both versions and an Update button where it can be done here", () => {
    expect(row(outdated)).toContain("Update available: Claude Code 2.1.350 to 2.1.351");
    expect(row(outdated)).toContain(">Update<");
  });
  it("says when the app updates itself, and offers no button", () => {
    const html = row({ ...outdated, offer: null, installed: { ...outdated.installed!, via: "publisher", update_route: "itself" } });
    expect(html).toContain("updates itself");
    expect(html).not.toContain("<button");
  });
  it("sends an app installed for everyone to the publisher's page", () => {
    const html = row({ ...outdated, offer: null, installed: { ...outdated.installed!, via: "all_users", update_route: "needs_admin" } });
    expect(html).toContain("app installer cannot update");
    expect(html).not.toContain(">Update<");
    expect(html).toContain("Publisher&#x27;s page");
  });
  it("waits while something else runs, and shows its turn in Update all", () => {
    expect(row(outdated, { blocked: true })).toContain("disabled");
    expect(row(outdated, { waiting: true })).toContain("Waiting for its turn");
  });
  it("keeps unknown unknown", () => {
    expect(row(installed)).toContain("Updates unknown");
    expect(row(installed)).not.toContain("Up to date");
  });
});

describe("a program installed for everyone", () => {
  it("says before the click that Windows asks, who the publisher is and which name to expect", () => {
    const html = row(git);
    for (const text of ["Windows asks for administrator permission", "you can say no", "The Git Development Community", "Johannes Schindelin", ">Update<"]) expect(html).toContain(text);
    expect(row(outdated)).not.toContain("administrator");
  });
  it("shows no to Windows as a cancelled update, not as an error", () => {
    const html = row({ ...git, job: { ...gitJob, state: "cancelled", failure: "declined_in_installer" } });
    expect(html).toContain("answered with no");
    expect(html).not.toContain('role="alert"');
    expect(html).toContain(">Update<");
  });
  it("does not claim that Stop stopped an installer Windows may have started", () => {
    expect(row({ ...git, job: { ...gitJob, state: "cancelled" } })).toContain("may still finish by itself");
    expect(row({ ...outdated, job: { ...job, action: "update", state: "cancelled" } })).not.toContain("may still finish");
  });
  it("says after Stop that new work waits for Windows' installer, and offers no second Stop", () => {
    const html = row({ ...git, offer: null, job: { ...gitJob, state: "finishing" } });
    expect(html).toContain("New tasks wait");
    expect(html).not.toContain("<button");
  });
  it("tells when the installer finished although the owner had stopped", () => {
    const html = row({ ...git, offer: null, job: { ...gitJob, state: "cancelled", version: "2.56.1.2" } });
    expect(html).toContain("Git 2.56.1.2 is ready");
    expect(html).not.toContain("may still finish");
  });
  it("asks to start AmericanAI normally when it runs as administrator", () => {
    const html = row({ ...git, offer: null, installed: { ...git.installed!, update_route: "start_normally" } });
    expect(html).toContain("Start it normally");
    expect(html).not.toContain(">Update<");
  });
  it("offers the publisher's page too after a failure", () => {
    const html = row({ ...git, job: { ...gitJob, state: "failed", failure: "no_update_found" } });
    expect(html).toContain("Publisher&#x27;s page");
    expect(html).toContain(">Update<");
  });
});

describe("updateAll", () => {
  const ended = (more: Partial<HelperJob>): HelperJob => ({ ...gitJob, state: "done", ...more });
  const go = async (first: HelperJob | Error) => {
    const ran: string[] = [];
    const states: UpdateAllState[] = [];
    let running = 0;
    await updateAll(
      [outdated, git],
      async (a) => {
        expect(++running).toBe(1);
        ran.push(a.id);
        await Promise.resolve();
        running--;
        if (a.id === "git") return ended({});
        if (first instanceof Error) throw first;
        return first;
      },
      (s) => states.push(s),
    );
    return { ran, states };
  };
  it("runs one after another and says which one waits", async () => {
    const { ran, states } = await go(ended({}));
    expect(ran).toEqual(["claude-code", "git"]);
    expect(states.map((s) => s.waiting)).toEqual([["git"], [], []]);
    expect(states.map((s) => s.active)).toEqual([true, true, false]);
  });
  it("goes on after a failure, a refusal and a no to Windows, and keeps each one's error", async () => {
    const refused = new Error("work is running");
    const a = await go(refused);
    expect(a.ran).toEqual(["claude-code", "git"]);
    expect(a.states.at(-1)?.errors).toEqual({ "claude-code": refused });
    expect((await go(ended({ state: "failed", failure: "other" }))).ran).toHaveLength(2);
    expect((await go(ended({ state: "cancelled", failure: "declined_in_installer" }))).ran).toHaveLength(2);
  });
  it("starts nothing more once the owner stopped", async () => {
    expect((await go(ended({ state: "cancelled" }))).ran).toEqual(["claude-code"]);
  });
});

describe("the notice", () => {
  const notice = (apps: HelperApp[]) => renderToStaticMarkup(createElement(HelperUpdateBannerView, { apps, onShow: none, onLater: none }));
  it("is one line, also for several programs, and nothing without an update", () => {
    expect(notice([])).toBe("");
    expect(notice([git])).toContain("Git 2.55.0 to 2.56.1.2");
    expect(notice([outdated, git])).toContain("Updates available: Claude Code and Git");
  });
  it("says why new work waits while a program is updated", () => {
    const busy = (state: HelperJob["state"]) => renderToStaticMarkup(createElement(UpdatingBanner, { app: { ...git, job: { ...gitJob, state } } }));
    expect(busy("running")).toContain("Git is being updated. New tasks wait");
    expect(busy("finishing")).toContain("installer may still be working");
  });
  it("puts all of them off with one Later", () => {
    expect(bannerApps([outdated, git], saveLater({}, [outdated, git]))).toEqual([]);
  });
});

describe("bannerApps", () => {
  it("mentions an update until the owner says Later, and again for a newer one", () => {
    expect(bannerApps([installed, outdated], {})).toEqual([outdated]);
    expect(bannerApps([outdated], { "claude-code": "2.1.351" })).toEqual([]);
    expect(bannerApps([outdated], { "claude-code": "2.1.350" })).toEqual([outdated]);
  });
  it("leaves out apps that update themselves or are being updated", () => {
    expect(bannerApps([{ ...outdated, installed: { ...outdated.installed!, update_route: "itself" } }], {})).toEqual([]);
    for (const state of ["running", "finishing"] as const) expect(bannerApps([{ ...outdated, job: { ...job, state } }], {})).toEqual([]);
  });
});

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { HelperApp, HelperJob } from "@/lib/api-helper-apps";
import { HelperAppCardView } from "./HelperAppCard";
import { HelperAppRow } from "./HelperAppUpdates";
import { bannerApp } from "./logic";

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
  winget_available: true,
  installed: null,
  update: { state: "unknown", problem: null },
  offer: { action: "install", command: "winget install --id Anthropic.ClaudeCode", consent: "c" },
  job: null,
};
const job: HelperJob = { id: "j", app_id: "claude-code", action: "install", state: "running", version: null, failure: null, details: null, started_at: "2026-12-20T10:00:00Z", finished_at: null };
const at = "2026-12-20T10:00:00Z";
const installed: HelperApp = { ...base, offer: null, installed: { version: "2.1.350", path: "C:/x/claude.exe", via: "winget", update_route: "here", problem: null } };
const outdated: HelperApp = { ...installed, update: { state: "available", from: "2.1.350", to: "2.1.351", checked_at: at }, offer: { action: "update", command: "winget upgrade", consent: "u" } };

const none = () => {};
const card = (app: HelperApp, error: unknown = null) => renderToStaticMarkup(createElement(HelperAppCardView, { app, busy: false, error, onStart: none, onCancel: none, onOpenPage: none, onLookAgain: none }));
const row = (app: HelperApp) => renderToStaticMarkup(createElement(HelperAppRow, { app, busy: false, error: null, onUpdate: none, onCancel: none, onOpenPage: none }));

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
    expect(html).toContain("needs administrator rights");
    expect(html).toContain("Publisher&#x27;s page");
  });
  it("keeps unknown unknown", () => {
    expect(row(installed)).toContain("Updates unknown");
    expect(row(installed)).not.toContain("Up to date");
  });
});

describe("bannerApp", () => {
  it("mentions an update until the owner says Later, and again for a newer one", () => {
    expect(bannerApp([installed, outdated], {})).toBe(outdated);
    expect(bannerApp([outdated], { "claude-code": "2.1.351" })).toBeNull();
    expect(bannerApp([outdated], { "claude-code": "2.1.350" })).toBe(outdated);
  });
  it("leaves out apps that update themselves or are being updated", () => {
    expect(bannerApp([{ ...outdated, installed: { ...outdated.installed!, update_route: "itself" } }], {})).toBeNull();
    expect(bannerApp([{ ...outdated, job }], {})).toBeNull();
  });
});

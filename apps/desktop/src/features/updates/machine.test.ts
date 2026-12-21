import { describe, expect, it } from "vitest";
import type { UpdateInfo, UpdateStatus } from "./api";
import { bannerPhase, DISMISS_MS, initialUpdateState, needsCheck, reduceUpdate, versionMode, type UpdateEvent, type UpdateState } from "./machine";

const v012: UpdateInfo = { version: "0.1.2", date: "2026-12-30T10:00:00Z", notes: "Update banner." };
const NOW = 1_800_000_000_000;

function status(patch: Partial<UpdateStatus> = {}): UpdateStatus {
  return { current_version: "0.1.1", configured: true, not_configured_reason: null, endpoint_hosts: ["github.com"], can_install: true, available: null, downloaded: false, ...patch };
}
const run = (events: UpdateEvent[], from: UpdateState = initialUpdateState) => events.reduce(reduceUpdate, from);
const checksOn: UpdateEvent = { type: "checksOn", on: true };
const found: UpdateEvent = { type: "checkFinished", result: { current_version: "0.1.1", update: v012, downloaded: false }, ownerAsked: false, now: NOW };

describe("update machine: available", () => {
  it("a background check that finds a version shows the banner when checks are on", () => {
    const s = run([checksOn, { type: "checkStarted", ownerAsked: false }, found]);
    expect(s.phase).toEqual({ kind: "available", update: v012 });
    expect(s.checking).toBe(false);
    expect(bannerPhase(s, NOW)?.kind).toBe("available");
    expect(versionMode(s)).toBe("update");
  });
  it("the backend's startup check is picked up from the status", () => {
    const s = run([checksOn, { type: "status", status: status({ available: v012 }) }]);
    expect(s.phase.kind).toBe("available");
    expect(s.currentVersion).toBe("0.1.1");
  });
  it("a check that finds nothing records up to date only when the owner asked", () => {
    const none = { current_version: "0.1.1", update: null, downloaded: false };
    expect(run([{ type: "checkFinished", result: none, ownerAsked: true, now: NOW }]).upToDateAt).toBe(NOW);
    expect(run([{ type: "checkFinished", result: none, ownerAsked: false, now: NOW }]).upToDateAt).toBeNull();
  });
});

describe("update machine: checks off", () => {
  it("shows no banner for an update nobody asked for, but the version control still offers it", () => {
    const s = run([{ type: "status", status: status({ available: v012 }) }]);
    expect(s.checksOn).toBe(false);
    expect(bannerPhase(s, NOW)).toBeNull();
    expect(versionMode(s)).toBe("update");
  });
  it("shows the banner once the owner checked by hand", () => {
    const s = run([{ type: "checkStarted", ownerAsked: true }, { ...found, ownerAsked: true }]);
    expect(bannerPhase(s, NOW)?.kind).toBe("available");
  });
  it("turning checks off hides a banner that only the background check produced", () => {
    const s = run([checksOn, found, { type: "checksOn", on: false }]);
    expect(bannerPhase(s, NOW)).toBeNull();
  });
});

describe("update machine: dismissed", () => {
  it("Later hides that version for 24 hours", () => {
    const s = run([checksOn, found, { type: "dismiss", now: NOW }]);
    expect(bannerPhase(s, NOW + 1000)).toBeNull();
    expect(bannerPhase(s, NOW + DISMISS_MS + 1)?.kind).toBe("available");
    // The status bar still offers it.
    expect(versionMode(s)).toBe("update");
  });
  it("a newer version is shown even while an older one is dismissed", () => {
    const v013 = { ...v012, version: "0.1.3" };
    const s = run([checksOn, found, { type: "dismiss", now: NOW }, { ...found, result: { current_version: "0.1.1", update: v013, downloaded: false } }]);
    expect(bannerPhase(s, NOW + 1000)?.kind).toBe("available");
  });
  it("starts empty, so a restart shows the banner again", () => {
    expect(initialUpdateState.dismissed).toBeNull();
  });
});

describe("update machine: a check while a download waits for the restart", () => {
  const ready = run([checksOn, found, { type: "downloadStarted" }, { type: "downloadFinished", outcome: { status: "ready", version: "0.1.2", size_bytes: 1 } }, { type: "waitForWork", on: true }]);
  it("keeps the same version ready, and the restart that was asked for", () => {
    const s = run([{ type: "checkStarted", ownerAsked: false }, { ...found, result: { current_version: "0.1.1", update: v012, downloaded: true } }], ready);
    expect(s.phase).toEqual({ kind: "ready", update: v012 });
    expect(s.waitingForWork).toBe(true);
    expect(versionMode(s)).toBe("ready");
  });
  it("offers a newer version as a new download, with no restart waiting for it", () => {
    const v013 = { ...v012, version: "0.1.3" };
    const s = run([{ ...found, result: { current_version: "0.1.1", update: v013, downloaded: false } }], ready);
    expect(s.phase).toEqual({ kind: "available", update: v013 });
    expect(s.waitingForWork).toBe(false);
  });
});

describe("update machine: the release is asked again before installing", () => {
  const asking = run([checksOn, found, { type: "downloadStarted" }, { type: "downloadFinished", outcome: { status: "ready", version: "0.1.2", size_bytes: 1 } }]);
  const installing = run([{ type: "installStarted" }], asking);
  const none = { current_version: "0.1.1", update: null, downloaded: false };

  it("without an answer the download stays ready and the question lets the owner decide", () => {
    const s = run([{ type: "installUnconfirmed" }], installing);
    expect(s).toMatchObject({ phase: { kind: "ready", update: v012 }, restartOpen: true, unconfirmed: true });
    // Going on, checking again, waiting or closing all leave that question behind.
    expect(run([{ type: "installStarted" }], s)).toMatchObject({ phase: { kind: "installing" }, unconfirmed: false });
    expect(run([{ type: "restartDialog", open: false }], s)).toMatchObject({ phase: { kind: "ready" }, restartOpen: false, unconfirmed: false });
    expect(run([{ type: "restartDialog", open: true }], s).unconfirmed).toBe(false);
  });
  it("a version withdrawn at the click closes the question and says so until dismissed", () => {
    const s = run([{ type: "installSuperseded", update: null }], installing);
    expect(s).toMatchObject({ phase: { kind: "withdrawn", update: v012 }, restartOpen: false, waitingForWork: false });
    expect(bannerPhase(s, NOW)?.kind).toBe("withdrawn");
    expect(versionMode(s)).toBe("plain");
    expect(run([{ type: "status", status: status() }], s).phase.kind).toBe("withdrawn");
    expect(run([{ type: "installStarted" }], s).phase.kind).toBe("withdrawn");
    expect(run([{ type: "clearFailure" }], s).phase.kind).toBe("idle");
  });
  it("a version withdrawn while the question is open, or while work is awaited, does the same", () => {
    const gone = [{ type: "checkFinished", result: none, ownerAsked: false, now: NOW } as const, { type: "status", status: status() } as const];
    for (const event of gone)
      for (const from of [asking, run([{ type: "waitForWork", on: true }], asking)]) expect(run([event], from)).toMatchObject({ phase: { kind: "withdrawn", update: v012 }, restartOpen: false, waitingForWork: false });
  });
  it("an update that was only found, never downloaded, just goes away", () => {
    expect(run([checksOn, found, { type: "checkFinished", result: none, ownerAsked: false, now: NOW }]).phase.kind).toBe("idle");
  });
  it("another package at the click is offered as a new download, and said to be a replacement", () => {
    const v013 = { ...v012, version: "0.1.3" };
    const s = run([{ type: "installSuperseded", update: v013 }], installing);
    expect(s).toMatchObject({ phase: { kind: "available", update: v013 }, restartOpen: false, replaced: true });
    expect(run([{ type: "downloadStarted" }], s).replaced).toBe(false);
    expect(run([checksOn, found]).replaced).toBe(false);
  });
  it("a step whose package is gone from the backend starts over with a check", () => {
    const s = run([{ type: "installFailed", message: "x", code: "update.signature_mismatch" }], installing);
    expect(run([{ type: "clearFailure" }], s).phase.kind).toBe("idle");
    expect(needsCheck({ stage: "download", message: "x", code: "update.download_superseded" })).toBe(true);
    expect(needsCheck({ stage: "install", message: "x", code: "update.installer_failed" })).toBe(false);
  });
});

describe("update machine: downloading", () => {
  const started = run([checksOn, found, { type: "downloadStarted" }]);
  it("starts with no progress and says only Downloading", () => {
    expect(started.phase).toEqual({ kind: "downloading", update: v012, progress: null });
    expect(started.ownerAsked).toBe(true);
    expect(versionMode(started)).toBe("downloading");
  });
  it("carries the real bytes from the updater, with or without a total", () => {
    const s = run([{ type: "progress", progress: { downloaded_bytes: 500, total_bytes: null } }], started);
    expect(s.phase).toMatchObject({ kind: "downloading", progress: { downloaded_bytes: 500, total_bytes: null } });
  });
  it("ignores a second download and status polls meanwhile", () => {
    const s = run([{ type: "downloadStarted" }, { type: "status", status: status({ available: v012 }) }], started);
    expect(s.phase.kind).toBe("downloading");
  });
  it("cannot start without a found update", () => {
    expect(run([{ type: "downloadStarted" }])).toBe(initialUpdateState);
  });
});

describe("update machine: installed (ready to restart)", () => {
  const ready = run([checksOn, found, { type: "downloadStarted" }, { type: "downloadFinished", outcome: { status: "ready", version: "0.1.2", size_bytes: 10 } }]);
  it("a verified download asks to restart, and only that", () => {
    expect(ready.phase).toEqual({ kind: "ready", update: v012 });
    expect(ready.restartOpen).toBe(true);
    expect(versionMode(ready)).toBe("ready");
    expect(bannerPhase(ready, NOW)?.kind).toBe("ready");
  });
  it("a downloaded update found in the status after the dialog closed is ready too", () => {
    expect(run([{ type: "status", status: status({ available: v012, downloaded: true }) }]).phase.kind).toBe("ready");
  });
  it("installing starts only from ready", () => {
    expect(run([{ type: "installStarted" }], ready).phase.kind).toBe("installing");
    expect(run([checksOn, found, { type: "installStarted" }]).phase.kind).toBe("available");
  });
  it("waiting for work is remembered, and cleared by installing", () => {
    const waiting = run([{ type: "waitForWork", on: true }], ready);
    expect(waiting.waitingForWork).toBe(true);
    expect(waiting.restartOpen).toBe(false);
    expect(run([{ type: "installStarted" }], waiting).waitingForWork).toBe(false);
  });
  it("the restart dialog opens only when there is something to install", () => {
    expect(run([{ type: "restartDialog", open: true }]).restartOpen).toBe(false);
  });
});

describe("update machine: error", () => {
  const downloading = run([checksOn, found, { type: "downloadStarted" }]);
  it("a signature failure never becomes ready, and retry needs a fresh check", () => {
    const s = run([{ type: "downloadFinished", outcome: { status: "signature_rejected", version: "0.1.2", detail: "bad sig" } }], downloading);
    expect(s.phase).toEqual({ kind: "rejected", update: v012, detail: "bad sig" });
    expect(s.restartOpen).toBe(false);
    expect(run([{ type: "installStarted" }], s).phase.kind).toBe("rejected");
    expect(run([{ type: "restartDialog", open: true }], s).restartOpen).toBe(false);
    // The backend forgot it; a status without it keeps the failure on screen.
    expect(run([{ type: "status", status: status() }], s).phase.kind).toBe("rejected");
    expect(bannerPhase(s, NOW)?.kind).toBe("rejected");
    expect(run([{ type: "clearFailure" }], s).phase.kind).toBe("idle");
  });
  it("an offline download keeps the update so Retry can download again", () => {
    const s = run([{ type: "downloadFailed", message: "offline", code: "update.check_failed" }], downloading);
    expect(s.phase).toMatchObject({ kind: "failed", failure: { stage: "download", message: "offline" } });
    expect(bannerPhase(s, NOW)?.kind).toBe("failed");
    expect(run([{ type: "status", status: status({ available: v012 }) }], s).phase.kind).toBe("failed");
    expect(run([{ type: "clearFailure" }], s).phase).toEqual({ kind: "available", update: v012 });
  });
  it("a refused install (no permission) goes back to ready, not to a download", () => {
    const installing = run([{ type: "downloadFinished", outcome: { status: "ready", version: "0.1.2", size_bytes: 1 } }, { type: "installStarted" }], downloading);
    const s = run([{ type: "installFailed", message: "denied", code: "permission_denied" }], installing);
    expect(s.phase).toMatchObject({ kind: "failed", failure: { stage: "install", code: "permission_denied" } });
    expect(run([{ type: "clearFailure" }], s).phase.kind).toBe("ready");
  });
  it("a failed background check keeps what was known and shows nothing", () => {
    const avail = run([checksOn, found]);
    const s = run([{ type: "checkStarted", ownerAsked: false }, { type: "checkFailed", ownerAsked: false, message: "offline", code: null }], avail);
    expect(s.phase.kind).toBe("available");
    expect(s.checking).toBe(false);
    const quiet = run([{ type: "checkStarted", ownerAsked: false }, { type: "checkFailed", ownerAsked: false, message: "offline", code: null }]);
    expect(quiet.phase.kind).toBe("idle");
  });
  it("a failed check the owner started is reported", () => {
    const s = run([{ type: "checkStarted", ownerAsked: true }, { type: "checkFailed", ownerAsked: true, message: "offline", code: "update.check_failed" }]);
    expect(s.phase).toMatchObject({ kind: "failed", update: null, failure: { stage: "check" } });
  });
});

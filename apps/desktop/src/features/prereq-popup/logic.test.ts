import { describe, expect, it } from "vitest";
import {
  applyStatus,
  assigneeFromValue,
  assigneeName,
  assigneeValue,
  bossEntryLabel,
  canRemindLater,
  closeLabel,
  commandFor,
  confirmBlocker,
  currentView,
  dialogTitle,
  employeeEntryLabel,
  installRoute,
  isDismissed,
  isInFlight,
  listedEmployees,
  liveMessage,
  nextFocusIndex,
  POLL_ERROR_TEXT,
  pollDelay,
  remindLaterUntil,
  statusView,
  visibleQueue,
  type Phase,
} from "./logic";
import { ASSIGNEES, DOTNET, NODE_NO_WINGET, REQUEST, RUST, status } from "./fixtures.test-data";

const NOW = Date.parse("2026-12-18T12:00:00Z");
const none = { closed: new Set<string>(), dismissed: {}, now: NOW };
const tracking = (s: ReturnType<typeof status> | null, pollErrors = 0): Phase => ({ kind: "tracking", request: REQUEST, status: s, pollErrors });

describe("dismissal", () => {
  it("remind later is 24 hours from now", () => {
    expect(remindLaterUntil(NOW)).toBe("2026-12-19T12:00:00.000Z");
    expect(remindLaterUntil(NOW, 1)).toBe("2026-12-18T13:00:00.000Z");
  });

  it("hides while the backend's or the local time is in the future", () => {
    expect(isDismissed({ ...RUST, dismissed_until: "2026-12-18T13:00:00Z" }, undefined, NOW)).toBe(true);
    expect(isDismissed(RUST, "2026-12-18T13:00:00Z", NOW)).toBe(true);
    expect(isDismissed({ ...RUST, dismissed_until: "2026-12-18T11:00:00Z" }, "2026-12-18T13:00:00Z", NOW)).toBe(true);
  });

  it("comes back once the time has passed, and at exactly that time", () => {
    expect(isDismissed({ ...RUST, dismissed_until: "2026-12-18T11:59:59Z" }, undefined, NOW)).toBe(false);
    expect(isDismissed({ ...RUST, dismissed_until: "2026-12-18T12:00:00Z" }, undefined, NOW)).toBe(false);
  });

  it("ignores values that are not dates instead of hiding for good", () => {
    expect(isDismissed({ ...RUST, dismissed_until: "never" }, "soon", NOW)).toBe(false);
    expect(isDismissed({ ...RUST, dismissed_until: null }, undefined, NOW)).toBe(false);
  });
});

describe("queue", () => {
  it("keeps the backend's order and drops closed, dismissed and duplicate entries", () => {
    const q = visibleQueue([RUST, DOTNET, NODE_NO_WINGET, RUST], { closed: new Set(["node"]), dismissed: {}, now: NOW });
    expect(q.map((p) => p.id)).toEqual(["rust", "dotnet-sdk-8"]);
    const d = visibleQueue([RUST, DOTNET], { ...none, dismissed: { rust: "2026-12-19T00:00:00Z" } });
    expect(d.map((p) => p.id)).toEqual(["dotnet-sdk-8"]);
  });

  it("shows the head of the queue in the ask phase, with the count", () => {
    const v = currentView(null, [RUST, DOTNET]);
    expect(v?.prereq.id).toBe("rust");
    expect(v?.phase.kind).toBe("ask");
    expect([v?.position, v?.total]).toEqual([1, 2]);
  });

  it("keeps the active tool shown after the backend stops listing it", () => {
    const v = currentView({ prereq: RUST, phase: tracking(status({ state: "installed", version: "1.84.0" })) }, [DOTNET]);
    expect(v?.prereq.id).toBe("rust");
    expect(v?.total).toBe(2);
    expect(currentView({ prereq: RUST, phase: { kind: "ask" } }, [RUST, DOTNET])?.total).toBe(2);
  });

  it("shows nothing when nothing is missing", () => {
    expect(currentView(null, [])).toBeNull();
  });
});

describe("status transitions", () => {
  it("accepts the first status and forward moves", () => {
    const w = status();
    expect(applyStatus(null, w, "req-1")).toBe(w);
    const i = status({ state: "installing", updated_at: "2026-12-18T10:00:05Z" });
    expect(applyStatus(w, i, "req-1")).toBe(i);
    const done = status({ state: "installed", version: "1.84.0", updated_at: "2026-12-18T10:01:00Z" });
    expect(applyStatus(i, done, "req-1")).toBe(done);
  });

  it("ignores other requests, backwards moves and older updates", () => {
    const i = status({ state: "installing", updated_at: "2026-12-18T10:00:05Z" });
    expect(applyStatus(i, status({ request_id: "req-2", state: "installed" }), "req-1")).toBe(i);
    expect(applyStatus(i, status({ state: "waiting", updated_at: "2026-12-18T10:00:09Z" }), "req-1")).toBe(i);
    expect(applyStatus(i, status({ state: "installing", updated_at: "2026-12-18T10:00:01Z" }), "req-1")).toBe(i);
    expect(applyStatus(null, status({ request_id: "req-2" }), "req-1")).toBeNull();
  });

  it("never replaces a final state", () => {
    const failed = status({ state: "failed", error: "exit code 1603" });
    expect(applyStatus(failed, status({ state: "installed", updated_at: "2026-12-18T11:00:00Z" }), "req-1")).toBe(failed);
    const ok = status({ state: "installed" });
    expect(applyStatus(ok, status({ state: "failed", updated_at: "2026-12-18T11:00:00Z" }), "req-1")).toBe(ok);
  });

  it("backs off after failed polls, up to 30 s", () => {
    expect(pollDelay(0, 2000)).toBe(2000);
    expect(pollDelay(2, 2000)).toBe(8000);
    expect(pollDelay(10, 2000)).toBe(30_000);
  });

  it("names the dismiss button by phase", () => {
    expect(closeLabel({ kind: "ask" })).toBe("Cancel");
    expect(closeLabel({ kind: "choose", error: null })).toBe("Cancel");
    expect(closeLabel({ kind: "sending" })).toBe("Hide");
    expect(closeLabel(tracking(null))).toBe("Hide");
    expect(closeLabel(tracking(status({ state: "installing" })))).toBe("Hide");
    expect(closeLabel(tracking(status({ state: "failed" })))).toBe("Close");
    expect(isInFlight(tracking(status({ state: "installed" })))).toBe(false);
  });

  it("offers Remind me later only before anything was requested", () => {
    expect(canRemindLater({ kind: "ask" })).toBe(true);
    expect(canRemindLater({ kind: "choose", error: null })).toBe(true);
    expect(canRemindLater({ kind: "sending" })).toBe(false);
    expect(canRemindLater(tracking(null))).toBe(false);
  });
});

describe("words", () => {
  it("never says installed before the backend reports it", () => {
    for (const s of [null, status(), status({ state: "installing" }), status({ state: "failed", error: "boom" })]) {
      expect(statusView(s, "Rust", "Linus").text).not.toMatch(/is installed/);
    }
    expect(statusView(status({ state: "installed", version: "1.84.0" }), "Rust", "Linus")).toEqual({ tone: "ok", label: "Installed", text: "Rust 1.84.0 is installed." });
    expect(statusView(status({ state: "installed" }), "Rust", "Linus").text).toBe("Rust is installed. The version was not reported.");
  });

  it("describes waiting, installing and failing, preferring the backend's assignee", () => {
    expect(statusView(null, "Rust", "Linus").text).toBe("Request sent to Linus. Waiting for the first update.");
    expect(statusView(status(), "Rust", "the company boss").text).toBe("Waiting for the company boss to start.");
    expect(statusView(status({ state: "installing", assignee_name: "Linus" }), "Rust", "Ada").text).toBe("Linus is installing Rust.");
    expect(statusView(status({ state: "failed", error: "exit code 1603" }), "Rust", "Ada")).toMatchObject({ tone: "danger", text: "Rust was not installed: exit code 1603" });
    expect(statusView(status({ state: "failed" }), "Rust", "Ada").text).toBe("Rust was not installed: no reason was given.");
  });

  it("titles the dialog by phase", () => {
    expect(dialogTitle(RUST, { kind: "ask" })).toBe("You're missing Rust");
    expect(dialogTitle(RUST, { kind: "sending" })).toBe("Installing Rust");
    expect(dialogTitle(RUST, tracking(status({ state: "installing" })))).toBe("Installing Rust");
    expect(dialogTitle(RUST, tracking(status({ state: "installed" })))).toBe("Rust is installed");
    expect(dialogTitle(RUST, tracking(status({ state: "failed" })))).toBe("Rust was not installed");
  });

  it("picks the install route from winget and the fallback page", () => {
    expect(installRoute(RUST)).toBe("winget");
    expect(installRoute(NODE_NO_WINGET)).toBe("download_page");
    expect(installRoute({ ...NODE_NO_WINGET, fallback_url: null })).toBe("none");
  });

  it("shows the command that will really run, licence flags included when ticked", () => {
    expect(commandFor(RUST, false)).toBe("winget install --id Rustlang.Rustup -e --source winget");
    expect(commandFor(RUST, true)).toBe("winget install --id Rustlang.Rustup -e --source winget --accept-package-agreements --accept-source-agreements");
    expect(commandFor({ ...RUST, command_with_licence: "from the backend" }, true)).toBe("from the backend");
    expect(commandFor({ ...RUST, command_with_licence: "from the backend" }, false)).toBe(RUST.command);
  });
});

describe("assignees", () => {
  it("round-trips select values", () => {
    expect(assigneeFromValue(assigneeValue({ kind: "boss" }))).toEqual({ kind: "boss" });
    expect(assigneeFromValue(assigneeValue({ kind: "employee", employee_id: "e:1" }))).toEqual({ kind: "employee", employee_id: "e:1" });
  });

  it("names the boss in the default entry and lists everyone else", () => {
    expect(bossEntryLabel(ASSIGNEES)).toBe("Company boss: Ada (default)");
    expect(bossEntryLabel([])).toBe("Company boss (default)");
    expect(listedEmployees(ASSIGNEES).map((o) => o.name)).toEqual(["Linus", "Grace"]);
    expect(employeeEntryLabel(ASSIGNEES[2]!)).toBe("Grace, Researcher (cannot install: workspace only)");
  });

  it("names who was asked", () => {
    expect(assigneeName({ kind: "boss" }, ASSIGNEES)).toBe("Ada");
    expect(assigneeName({ kind: "boss" }, [])).toBe("the company boss");
    expect(assigneeName({ kind: "employee", employee_id: "e-dev" }, ASSIGNEES)).toBe("Linus");
  });

  it("blocks confirming for unknown employees or ones who cannot install", () => {
    expect(confirmBlocker({ kind: "boss" }, [])).toBeNull();
    expect(confirmBlocker({ kind: "employee", employee_id: "e-dev" }, ASSIGNEES)).toBeNull();
    expect(confirmBlocker({ kind: "employee", employee_id: "e-res" }, ASSIGNEES)).toBe("Grace cannot install software: workspace only");
    expect(confirmBlocker({ kind: "employee", employee_id: "gone" }, ASSIGNEES)).toBe("Choose who installs it.");
  });
});

describe("focus trap", () => {
  it("wraps Tab and Shift+Tab", () => {
    expect(nextFocusIndex(3, 2, false)).toBe(0);
    expect(nextFocusIndex(3, 0, true)).toBe(2);
    expect(nextFocusIndex(3, 1, false)).toBe(2);
    expect(nextFocusIndex(3, -1, false)).toBe(0);
    expect(nextFocusIndex(3, -1, true)).toBe(2);
    expect(nextFocusIndex(0, -1, false)).toBe(-1);
  });
});

describe("liveMessage", () => {
  const tracking = (st: Parameters<typeof statusView>[0], pollErrors = 0): Phase => ({ kind: "tracking", request: REQUEST, status: st, pollErrors });

  it("is empty until there is something to say, then gives the download-page notice", () => {
    expect(liveMessage({ kind: "ask" }, null, "Ada", null)).toBe("");
    expect(liveMessage({ kind: "choose", error: null }, null, "Ada", undefined)).toBe("");
    expect(liveMessage({ kind: "ask" }, null, "Ada", "The page is open.")).toBe("The page is open.");
  });

  it("says the request is being sent, then each status as label and sentence", () => {
    expect(liveMessage({ kind: "sending" }, null, "Linus", null)).toBe("Sending the request to Linus.");
    const st = status({ state: "installing" });
    const phase = tracking(st);
    const view = statusView(st, "Rust", "Linus");
    expect(liveMessage(phase, view, "Linus", null)).toBe(`${view.label}: ${view.text}`);
  });

  it("adds failed polls while the install runs, but not once it is finished", () => {
    const running = status({ state: "installing" });
    expect(liveMessage(tracking(running, 2), statusView(running, "Rust", "Linus"), "Linus", null)).toContain(POLL_ERROR_TEXT);
    const done = status({ state: "installed", version: "1.84.0" });
    expect(liveMessage(tracking(done, 2), statusView(done, "Rust", "Linus"), "Linus", null)).not.toContain(POLL_ERROR_TEXT);
  });
});

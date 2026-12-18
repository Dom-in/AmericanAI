import { describe, expect, it } from "vitest";
import type { SessionState } from "./api-session";
import { describeIdle, idleExpired, idleLockApplies, needsReauthentication, newPassphraseProblem } from "./session";

const state = (over: Partial<SessionState>): SessionState => ({ mode: "locked", locked: false, user: null, candidates: [], idle_timeout_secs: 1800, available: true, ...over });

describe("app lock", () => {
  it("applies the idle lock only with a passphrase set and someone signed in", () => {
    expect(idleLockApplies(state({}))).toBe(true);
    expect(idleLockApplies(state({ mode: "unlocked" }))).toBe(false);
    expect(idleLockApplies(state({ locked: true }))).toBe(false);
    expect(idleLockApplies(state({ idle_timeout_secs: 0 }))).toBe(false);
    expect(idleLockApplies(undefined)).toBe(false);
  });

  it("locks exactly at the idle timeout", () => {
    expect(idleExpired(0, 1_799_999, 1800)).toBe(false);
    expect(idleExpired(0, 1_800_000, 1800)).toBe(true);
    expect(idleExpired(0, 10_000_000, 0)).toBe(false);
  });

  it("describes the timeout", () => {
    expect(describeIdle(1800)).toBe("30 minutes");
    expect(describeIdle(3600)).toBe("1 hour");
    expect(describeIdle(90)).toBe("90 seconds");
  });

  it("checks new passphrases like the backend", () => {
    expect(newPassphraseProblem("short", "short")).toContain("8");
    expect(newPassphraseProblem("aaaaaaaaaa", "aaaaaaaaaa")).toContain("repeated");
    expect(newPassphraseProblem("long enough", "long enougH")).toContain("differ");
    expect(newPassphraseProblem("long enough", "long enough")).toBeNull();
  });

  it("recognises a request to enter the passphrase again", () => {
    expect(needsReauthentication("permission denied: re-authentication required")).toBe(true);
    expect(needsReauthentication("permission denied: invalid credentials")).toBe(false);
  });
});

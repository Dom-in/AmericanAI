import { describe, expect, it } from "vitest";
import { NOTHING_SEEN, closeWhatsNew, decideWhatsNew, isNewer, whatsNewStep, type Screen, type Seen } from "./logic";
import { highlightsFor } from "./notes";

const hasHighlights = (v: string) => highlightsFor(v) !== null;

/** A window over stored preferences: each look saves what the step asks, like the host's effect. */
function windowOn(stored: string | null, current: string) {
  const prefs = { lastSeen: stored };
  let seen: Seen = NOTHING_SEEN;
  const saves: string[] = [];
  const look = (screen: Screen) => {
    const step = whatsNewStep({ current, lastSeen: prefs.lastSeen, screen, hasHighlights }, seen);
    if (step.save) {
      seen = { ...seen, saved: step.save };
      prefs.lastSeen = step.save;
      saves.push(step.save);
    }
    return step.show;
  };
  const close = () => {
    seen = closeWhatsNew(current);
    prefs.lastSeen = current;
    saves.push(current);
  };
  return { prefs, saves, look, close };
}

describe("what's new", () => {
  it("a fresh install shows nothing and stores the version", () => {
    const w = windowOn(null, "0.1.2");
    expect(w.look("setup")).toBe(false);
    expect(w.prefs.lastSeen).toBe("0.1.2");
    // Setup finished: still nothing, and nothing saved twice.
    expect(w.look("main")).toBe(false);
    expect(w.saves).toEqual(["0.1.2"]);
  });

  it("an upgrade shows the popup once, and closing it stores the version", () => {
    const w = windowOn("0.1.1", "0.1.2");
    expect(w.look("main")).toBe(true);
    expect(w.look("main")).toBe(true);
    expect(w.prefs.lastSeen).toBe("0.1.1"); // not stored until closed
    w.close();
    expect(w.prefs.lastSeen).toBe("0.1.2");
    expect(w.look("main")).toBe(false);
    // The next start reads the stored version.
    expect(windowOn(w.prefs.lastSeen, "0.1.2").look("main")).toBe(false);
  });

  it("an update from a build that stored nothing (before 0.1.2) shows the popup", () => {
    expect(windowOn(null, "0.1.2").look("main")).toBe(true);
  });

  it("waits for the main screen: nothing over the first-run setup", () => {
    const w = windowOn("0.1.1", "0.1.2");
    expect(w.look("setup")).toBe(false);
    expect(w.saves).toEqual([]);
    expect(w.look("main")).toBe(true);
  });

  it("the same version shows nothing and saves nothing", () => {
    const w = windowOn("0.1.2", "0.1.2");
    expect(w.look("main")).toBe(false);
    expect(w.saves).toEqual([]);
  });

  it("a version with no notes shows nothing and stores the version", () => {
    const w = windowOn("0.1.2", "0.1.999");
    expect(highlightsFor("0.1.999")).toBeNull();
    expect(w.look("main")).toBe(false);
    expect(w.saves).toEqual(["0.1.999"]);
  });

  it("an older version (a downgrade) shows nothing and stores it", () => {
    expect(decideWhatsNew({ current: "0.1.2", lastSeen: "0.2.0", screen: "main", hasHighlights })).toBe("store");
  });

  it("compares versions by number", () => {
    expect(isNewer("0.1.10", "0.1.9")).toBe(true);
    expect(isNewer("0.2.0", "0.1.9")).toBe(true);
    expect(isNewer("0.1.2", "0.1.2")).toBe(false);
    expect(isNewer("0.1.1", "0.1.2")).toBe(false);
    expect(isNewer("1.0.0-beta", "0.9.0")).toBe(true);
    expect(isNewer("odd", "0.1.2")).toBe(true);
  });
});

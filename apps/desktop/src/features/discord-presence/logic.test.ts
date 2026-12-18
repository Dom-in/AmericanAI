import { describe, expect, it } from "vitest";
import { BASIC, IDLE, SETTINGS } from "./fixtures.test-data";
import { DEFAULT_SETTINGS, badgeKind, detailHint, formatElapsed, sameSettings, sharingSummary, statusLine, withChange } from "./logic";

describe("statusLine", () => {
  it("says Off whenever it is turned off, whatever the backend last said", () => {
    expect(statusLine(false, { state: "connected" })).toEqual({ tone: "neutral", text: "Off" });
    expect(statusLine(false, null).text).toBe("Off");
  });

  it("names each connection state", () => {
    expect(statusLine(true, { state: "connected" })).toEqual({ tone: "ok", text: "Connected to Discord" });
    expect(statusLine(true, { state: "not_running" }).text).toMatch(/^Discord not running/);
    expect(statusLine(true, { state: "connecting" }).text).toBe("Connecting to Discord");
    expect(statusLine(true, { state: "off" }).text).toBe("Connecting to Discord");
    expect(statusLine(true, { state: "refused", message: "Invalid Client ID" })).toEqual({ tone: "warn", text: "Discord refused the connection: Invalid Client ID" });
    expect(statusLine(true, null).text).toBe("Checking Discord");
  });
});

describe("formatElapsed", () => {
  it("matches Discord's format", () => {
    expect(formatElapsed(100, 100_000 + 5_000)).toBe("00:05 elapsed");
    expect(formatElapsed(100, (100 + 7 * 60 + 9) * 1000)).toBe("07:09 elapsed");
    expect(formatElapsed(100, (100 + 3723) * 1000)).toBe("1:02:03 elapsed");
  });

  it("never goes negative when the clock is behind", () => {
    expect(formatElapsed(1000, 0)).toBe("00:00 elapsed");
  });
});

describe("settings helpers", () => {
  it("defaults to on, basic, time and button shown", () => {
    expect(DEFAULT_SETTINGS).toEqual({ enabled: true, detail: "basic", show_elapsed_time: true, show_button: true });
  });

  it("changes one field without touching the others", () => {
    const next = withChange(SETTINGS, "detail", "detailed");
    expect(next).toEqual({ ...SETTINGS, detail: "detailed" });
    expect(SETTINGS.detail).toBe("basic");
    expect(sameSettings(next, SETTINGS)).toBe(false);
    expect(sameSettings({ ...SETTINGS }, SETTINGS)).toBe(true);
  });

  it("summarises what friends see", () => {
    expect(sharingSummary({ ...SETTINGS, enabled: false })).toBe("Nothing is shared on Discord.");
    expect(sharingSummary(SETTINGS)).toBe("Friends see that you are running an AI company and how many employees are working, how long AmericanAI has been open and a Try AmericanAI button.");
    expect(sharingSummary({ ...SETTINGS, detail: "detailed", show_elapsed_time: false, show_button: false })).toBe("Friends see your company name and what the work is about.");
  });

  it("promises never to share task text in the detailed hint", () => {
    expect(detailHint("basic")).toMatch(/No names/);
    expect(detailHint("detailed")).toMatch(/Never task text, prompts, file paths or conversations/);
  });
});

describe("badgeKind", () => {
  it("reads the small image key", () => {
    expect(badgeKind(BASIC)).toBe("working");
    expect(badgeKind(IDLE)).toBe("idle");
    expect(badgeKind({ ...BASIC, assets: { ...BASIC.assets, small_image: undefined } })).toBeNull();
    expect(badgeKind({ ...BASIC, assets: { ...BASIC.assets, small_image: "other" } })).toBeNull();
  });
});

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Announcer } from "@/components/Announcer";
import { announce, debouncedAnnouncer, regionText, resultCountText, subscribeAnnouncements, type Announcement } from "./announce";

describe("announce", () => {
  it("delivers to every subscriber with its politeness, and stops after unsubscribe", () => {
    const a: Announcement[] = [];
    const b: Announcement[] = [];
    const offA = subscribeAnnouncements((x) => a.push(x));
    const offB = subscribeAnnouncements((x) => b.push(x));
    announce("Reply from gpt-5 finished");
    announce("Connection lost", "assertive");
    offA();
    announce("Third");
    offB();
    expect(a.map((x) => [x.text, x.politeness])).toEqual([
      ["Reply from gpt-5 finished", "polite"],
      ["Connection lost", "assertive"],
    ]);
    expect(b.map((x) => x.text)).toEqual(["Reply from gpt-5 finished", "Connection lost", "Third"]);
  });

  it("ignores empty text and collapses whitespace", () => {
    const got: string[] = [];
    const off = subscribeAnnouncements((x) => got.push(x.text));
    announce("   ");
    announce("  two \n lines ");
    off();
    expect(got).toEqual(["two lines"]);
  });

  it("changes the region text when the same message is announced twice in a row", () => {
    const got: string[] = [];
    const off = subscribeAnnouncements((x) => got.push(regionText(x)));
    announce("3 results");
    announce("3 results");
    off();
    expect(got[0]).not.toBe(got[1]);
    expect(got.map((t) => t.trim())).toEqual(["3 results", "3 results"]);
  });
});

describe("debouncedAnnouncer", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("announces only the last value once typing pauses, and never repeats an unchanged value", () => {
    vi.useFakeTimers();
    const got: string[] = [];
    const off = subscribeAnnouncements((x) => got.push(x.text));
    const counter = debouncedAnnouncer(300);
    counter.push("9 results");
    vi.advanceTimersByTime(100);
    counter.push("4 results");
    vi.advanceTimersByTime(299);
    expect(got).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(got).toEqual(["4 results"]);
    counter.push("4 results");
    vi.advanceTimersByTime(300);
    expect(got).toEqual(["4 results"]);
    counter.push("No results");
    counter.cancel();
    vi.advanceTimersByTime(1000);
    expect(got).toEqual(["4 results"]);
    off();
  });
});

describe("resultCountText", () => {
  it("reads naturally for zero, one and many", () => {
    expect(resultCountText(0)).toBe("No results");
    expect(resultCountText(1)).toBe("1 result");
    expect(resultCountText(12, "model")).toBe("12 models");
  });
});

describe("<Announcer>", () => {
  it("renders persistent, empty polite and assertive regions before anything is announced", () => {
    const html = renderToStaticMarkup(createElement(Announcer));
    expect(html).toContain('role="status" aria-live="polite" aria-atomic="true"></div>');
    expect(html).toContain('role="alert" aria-live="assertive" aria-atomic="true"></div>');
    expect(html).toContain('class="sr-only"');
  });
});

import { describe, expect, it } from "vitest";
import { isAppRoute, screenForPath } from "./notifyFocus";

describe("screenForPath", () => {
  it("names the aai-notify screen of a route", () => {
    expect(screenForPath("/")).toEqual({ screen: "home" });
    expect(screenForPath("/reviews")).toEqual({ screen: "reviews" });
    expect(screenForPath("/questions")).toEqual({ screen: "questions" });
    expect(screenForPath("/tasks/t-1")).toEqual({ screen: "task", id: "t-1" });
    expect(screenForPath("/agents/r-9")).toEqual({ screen: "run", id: "r-9" });
    expect(screenForPath("/connections")).toEqual({ screen: "accounts" });
    expect(screenForPath("/automations")).toEqual({ screen: "automations" });
    expect(screenForPath("/budgets")).toEqual({ screen: "budget" });
  });

  it("knows nothing about other screens", () => {
    expect(screenForPath("/tasks")).toBeNull();
    expect(screenForPath("/audit")).toBeNull();
  });
});

describe("isAppRoute", () => {
  it("follows only in-app routes", () => {
    expect(isAppRoute("/reviews")).toBe(true);
    expect(isAppRoute("//evil.example")).toBe(false);
    expect(isAppRoute("https://evil.example")).toBe(false);
    expect(isAppRoute(42)).toBe(false);
  });
});

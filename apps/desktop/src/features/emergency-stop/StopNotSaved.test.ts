import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { EmergencyStopState } from "@/lib/api";
import { StopNotSaved } from "./StopNotSaved";

const shown = (state: EmergencyStopState | undefined) => renderToStaticMarkup(createElement(StopNotSaved, { state }));

describe("StopNotSaved", () => {
  it("warns only while an engaged stop is not saved", () => {
    expect(shown({ engaged: true, saved: false, active_turns: 0 })).toContain('role="alert"');
    expect(shown({ engaged: true, saved: false, active_turns: 0 })).toContain("if the app restarts before it is saved");
    expect(shown({ engaged: true, saved: true, active_turns: 0 })).toBe("");
    expect(shown({ engaged: false, saved: true, active_turns: 0 })).toBe("");
    expect(shown(undefined)).toBe("");
  });
});

/**
 * Rendering tests: vitest runs in node without a DOM library, so these render
 * the panel to static markup with the guard overview already in the cache.
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { patternProblem, type GuardApi, type GuardOverview } from "@/lib/api-guard";
import { GUARD_KEY, GuardPanel } from "./GuardPanel";

const BASE: GuardOverview = {
  always_on: true,
  rules: [
    { kind: "recursive_delete", description: "deletes a folder and everything in it" },
    { kind: "force_push", description: "overwrites or deletes history on a remote repository" },
    { kind: "some_new_kind", description: "does something new" },
  ],
  extra_patterns: [],
  max_patterns: 50,
  recent_holds: [],
};

const api = (): GuardApi => {
  const never = () => new Promise<never>(() => {});
  return { overview: vi.fn(never), setPatterns: vi.fn(never) };
};

function render(data: GuardOverview | null) {
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  if (data) client.setQueryData(GUARD_KEY, data);
  const html = renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(GuardPanel, { api: api() })));
  return { html, text: html.replace(/<[^>]+>/g, " ").replace(/&#x27;/g, "'").replace(/\s+/g, " ").trim() };
}

describe("GuardPanel", () => {
  it("shows a skeleton until the backend answers", () => {
    expect(render(null).html).toContain("skeleton");
  });

  it("is always on, lists what it covers and offers no off switch", () => {
    const { html, text } = render(BASE);
    expect(text).toContain("Always on");
    expect(text).toContain("Deletes a folder and everything in it");
    expect(text).toContain("Overwrites or deletes history on a remote repository");
    // A kind this build does not know keeps the backend's English.
    expect(text).toContain("does something new");
    expect(html).not.toContain('role="switch"');
    expect(text).toContain("No extra patterns yet.");
    expect(text).toContain("0 of 50");
    expect(text).toContain("No held calls yet.");
    expect(text).toContain("Script files a command runs");
  });

  it("lists extra patterns and recent holds", () => {
    const { text } = render({
      ...BASE,
      extra_patterns: ["terraform destroy"],
      recent_holds: [{ approval_id: "a1", at: "2026-12-18T10:00:00Z", tool: "shell.run", note: "Destructive action: `rm -rf build` deletes a folder", status: "pending" }],
    });
    expect(text).toContain("terraform destroy");
    expect(text).toContain("1 of 50");
    expect(text).toContain("rm -rf build");
    expect(text).toContain("Waiting");
  });

  it("checks a pattern the way the backend does", () => {
    expect(patternProblem("  ")).toBe("empty");
    expect(patternProblem("* destroy")).toBe("wildcard");
    expect(patternProblem("a b c d e f g h i")).toBe("words");
    expect(patternProblem("x".repeat(65))).toBe("long");
    expect(patternProblem("terraform destroy")).toBeNull();
  });
});

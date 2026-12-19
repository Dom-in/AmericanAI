/** Rendering tests for the run screen's project notes panel (static markup, no DOM). */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import type { RunProjectNotes } from "@/lib/api";
import { ProjectNotesPanel } from "./ProjectNotesPanel";

const text = (html: string) => html.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");

const NOTES: RunProjectNotes = {
  run_id: "run-1",
  checkout: "E:/work/repo",
  files: [
    { path: "AGENTS.md", kind: "agents_md", chars: 120, truncated: false, listed_only: false },
    { path: "CLAUDE.md", kind: "claude_md", chars: 4000, truncated: true, listed_only: false },
    { path: "apps/web/AGENTS.md", kind: "agents_md", chars: 0, truncated: false, listed_only: true },
    { path: ".agents/skills/release/SKILL.md", kind: "skill", chars: 0, truncated: false, listed_only: true },
  ],
  skills: [{ name: "release", description: "Cut a release.", path: ".agents/skills/release/SKILL.md" }],
  warnings: ["CLAUDE.md was cut to fit the project notes size limit"],
  truncated: true,
  updated_at: "2026-12-19T10:00:00Z",
};

describe("ProjectNotesPanel", () => {
  it("lists every file used, how much of it, and the size warning", () => {
    const out = text(renderToStaticMarkup(createElement(ProjectNotesPanel, { notes: NOTES })));
    expect(out).toContain("Project notes from the repository");
    expect(out).toContain("untrusted notes");
    expect(out).toContain("AGENTS.md");
    expect(out).toContain("Characters: 120");
    expect(out).toContain("Cut to fit, characters kept: 4000");
    expect(out).toContain("apps/web/AGENTS.md");
    expect(out).toContain("Listed only, read on demand");
    expect(out).toContain("Repository skill (name and description only)");
    expect(out).toContain("CLAUDE.md was cut");
  });

  it("renders nothing for a run that did not work in a repository", () => {
    expect(renderToStaticMarkup(createElement(ProjectNotesPanel, { notes: null }))).toBe("");
    expect(renderToStaticMarkup(createElement(ProjectNotesPanel, { notes: { ...NOTES, files: [] } }))).toBe("");
  });
});

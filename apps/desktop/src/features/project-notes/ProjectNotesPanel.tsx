import { Panel } from "@/components/ui";
import type { AgentFileKind, RunProjectNotes } from "@/lib/api";
import { t } from "@/lib/i18n";

const KIND_KEY: Record<AgentFileKind, string> = {
  agents_md: "projectNotes.kindAgentsMd",
  claude_md: "projectNotes.kindClaudeMd",
  gemini_md: "projectNotes.kindGeminiMd",
  copilot_instructions: "projectNotes.kindCopilot",
  cursor_rule: "projectNotes.kindCursor",
  skill: "projectNotes.kindSkill",
};

/** Which of the repository's agent instruction files a run was given, as untrusted notes. */
export function ProjectNotesPanel({ notes }: { notes: RunProjectNotes | null | undefined }) {
  if (!notes || notes.files.length === 0) return null;
  return (
    <Panel title={t("projectNotes.title")} flush>
      <p className="muted panel-note">{t("projectNotes.untrusted")}</p>
      <ul className="fact-list">
        {notes.files.map((f) => (
          <li key={f.path}>
            <span className="truncate">
              <span className="mono selectable">{f.path}</span> <span className="muted">{t(KIND_KEY[f.kind])}</span>
            </span>
            <span className={f.truncated ? "tone-warn" : "faint"}>
              {f.listed_only ? t("projectNotes.listedOnly") : f.truncated ? t("projectNotes.cut", { count: f.chars }) : t("projectNotes.included", { count: f.chars })}
            </span>
          </li>
        ))}
      </ul>
      {notes.warnings.length > 0 && (
        <ul className="fact-list">
          {notes.warnings.map((w) => (
            <li key={w}>
              <span className="tone-warn selectable">{w}</span>
            </li>
          ))}
        </ul>
      )}
    </Panel>
  );
}

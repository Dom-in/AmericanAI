import { Pencil, Undo2 } from "lucide-react";
import { useId } from "react";
import { Button, ErrorState, cx } from "@/components/ui";
import type { DraftEdit, TextChange } from "@/lib/api-draft-cards";
import { formatRelative } from "@/lib/format";
import { diffLines } from "@/lib/handbook";
import { t } from "@/lib/i18n";
import { labelKey } from "./logic";
import type { DraftState } from "./useDraftCard";
import "./draft-cards.css";

const label = (name: string) => {
  const key = labelKey(name);
  return key ? t(`draftCards.field.${key}`) : name;
};

/**
 * The text an employee wants to send, on the approval card. It reads as text, and "Edit text"
 * turns it into boxes with what changed underneath. Shows nothing for calls without such text.
 *
 * Props: `draft` from `useDraftCard(approvalId)`; `tool`, the held tool's id; `disabled` while deciding.
 * The card that mounts this sends `draft.changed` with `draftCardsApi.approve`.
 */
export function DraftText({ draft, tool, disabled = false }: { draft: DraftState; tool: string; disabled?: boolean }) {
  const id = useId();
  if (draft.error) return <ErrorState compact error={draft.error} title={t("draftCards.loadFailed")} />;
  if (draft.fields.length === 0) return null;
  return (
    <section className="draft-card" aria-label={t("draftCards.title")}>
      <header className="draft-head">
        <strong>{t("draftCards.title")}</strong>
        {draft.editing ? (
          <Button size="sm" variant="ghost" icon={Undo2} onClick={draft.reset} disabled={disabled}>
            {t("draftCards.useOriginal")}
          </Button>
        ) : (
          <Button size="sm" icon={Pencil} onClick={draft.edit} disabled={disabled}>
            {t("draftCards.edit")}
          </Button>
        )}
      </header>
      {draft.fields.map((f, i) =>
        draft.editing ? (
          <div key={f.name} className="draft-field">
            <label htmlFor={`${id}-${f.name}`}>{label(f.name)}</label>
            <textarea id={`${id}-${f.name}`} className="textarea" rows={Math.min(12, Math.max(2, f.text.split("\n").length + 1))} value={draft.texts[f.name] ?? f.text} autoFocus={i === 0} disabled={disabled} onChange={(e) => draft.setText(f.name, e.target.value)} />
          </div>
        ) : (
          <div key={f.name} className="draft-field">
            {draft.fields.length > 1 && <span className="faint">{label(f.name)}</span>}
            <p className="draft-text selectable">{f.text}</p>
          </div>
        ),
      )}
      {tool === "git.open_pull_request" && <p className="faint">{t("draftCards.pullRequestHint")}</p>}
      {draft.isBlank && (
        <p className="tone-danger" role="alert">
          {t("draftCards.blank")}
        </p>
      )}
      {draft.isChanged && !draft.isBlank && (
        <>
          <TextChanges changes={draft.fields.filter((f) => draft.changed[f.name] !== undefined).map((f) => ({ name: f.name, before: f.text, after: draft.changed[f.name] ?? f.text }))} />
          <p className="faint">{t("draftCards.covers")}</p>
        </>
      )}
    </section>
  );
}

/** Each changed text, line by line: what the employee wrote and what is sent instead. */
export function TextChanges({ changes }: { changes: readonly TextChange[] }) {
  return (
    <>
      {changes.map((c) => (
        <figure key={c.name} className="draft-changes">
          <figcaption className="faint">{changes.length > 1 ? t("draftCards.changesIn", { field: label(c.name) }) : t("draftCards.changes")}</figcaption>
          <pre className="draft-diff selectable">
            {diffLines(c.before.replace(/\r\n?/g, "\n"), c.after).map((l, i) => (
              <span key={i} className={cx("draft-line", `is-${l.kind}`)}>
                <span aria-hidden>{l.kind === "added" ? "+ " : l.kind === "removed" ? "- " : "  "}</span>
                {l.kind !== "same" && <span className="sr-only">{l.kind === "added" ? t("draftCards.after") : t("draftCards.before")} </span>}
                {l.text}
              </span>
            ))}
          </pre>
        </figure>
      ))}
    </>
  );
}

/** On a decided request: the owner changed the text; open it to see before and after. */
export function EditedText({ edit }: { edit: DraftEdit }) {
  return (
    <details className="draft-edited">
      <summary>{t("draftCards.edited", { when: formatRelative(edit.edited_at) })}</summary>
      <TextChanges changes={edit.changes} />
    </details>
  );
}

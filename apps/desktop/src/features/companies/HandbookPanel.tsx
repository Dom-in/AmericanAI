import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { BookOpen, History, Pencil, RotateCcw } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, Field, Panel, Skeleton, cx } from "@/components/ui";
import type { Company } from "@/lib/api";
import { handbookApi, type CompanyHandbook, type HandbookVersion } from "@/lib/api-handbook";
import { queryKeys } from "@/lib/events";
import { formatInt, formatRelative } from "@/lib/format";
import { currentHandbook, diffCounts, diffLines } from "@/lib/handbook";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";
import "./handbook.css";

/**
 * The company handbook: standing instructions the owner writes once for
 * every employee. Each save is a new version; the history shows every
 * version with a diff, and restoring one saves its text again. Saving is the
 * owner's decision and is audited. The handbook grants no permission.
 */
export function HandbookPanel({ company }: { company: Company }) {
  const handbook = useQuery({ queryKey: queryKeys.companyHandbook(company.id), queryFn: () => handbookApi.get(company.id) });
  const [editing, setEditing] = useState(false);
  const [showHistory, setShowHistory] = useState(false);
  const h = handbook.data;
  const current = currentHandbook(h);
  const latest = h?.versions[0] ?? null;

  return (
    <Panel
      title={t("handbook.title")}
      actions={
        h &&
        !editing && (
          <>
            {h.versions.length > 0 && (
              <Button size="sm" icon={History} onClick={() => setShowHistory((s) => !s)} aria-expanded={showHistory}>
                {showHistory ? t("handbook.hideHistory") : t("handbook.history", { count: h.versions.length })}
              </Button>
            )}
            {current && (
              <Button size="sm" icon={Pencil} onClick={() => setEditing(true)}>
                {t("common.edit")}
              </Button>
            )}
          </>
        )
      }
    >
      <p className="muted handbook-lede">{t("handbook.lede", { company: company.name })}</p>
      <p className="handbook-limit">{t("handbook.noPermissions")}</p>
      {handbook.error && <ErrorState compact error={handbook.error} title={t("handbook.loadFailed")} onRetry={() => void handbook.refetch()} />}
      {handbook.isPending && <Skeleton lines={3} />}
      {h && editing && <HandbookEditor company={company} handbook={h} onDone={() => setEditing(false)} />}
      {h && !editing && current && (
        <div className="handbook-current">
          <pre className="handbook-body selectable">{current.body}</pre>
          <p className="faint">{t("handbook.versionMeta", { version: current.version, author: current.author, when: formatRelative(current.created_at) })}</p>
        </div>
      )}
      {h && !editing && !current && (
        <EmptyState
          compact
          icon={BookOpen}
          title={latest ? t("handbook.clearedTitle") : t("handbook.emptyTitle")}
          actions={
            <Button variant="primary" icon={Pencil} onClick={() => setEditing(true)}>
              {t("handbook.write")}
            </Button>
          }
        >
          <p>{latest ? t("handbook.clearedBody", { version: latest.version }) : t("handbook.emptyBody")}</p>
        </EmptyState>
      )}
      {h && showHistory && !editing && <HandbookHistory company={company} handbook={h} />}
    </Panel>
  );
}

function useSaveHandbook(company: Company, onSaved: (v: HandbookVersion) => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (save: { body: string; note: string | null; base: number | null }) => handbookApi.save(company.id, { body: save.body, note: save.note, base_version: save.base }),
    onSuccess: (v) => {
      void client.invalidateQueries({ queryKey: queryKeys.companyHandbook(company.id) });
      toast("success", t("handbook.saved", { version: v.version }));
      onSaved(v);
    },
    onError: (err) => {
      // A conflict means someone else saved first: reload so the next edit starts from it.
      void client.invalidateQueries({ queryKey: queryKeys.companyHandbook(company.id) });
      toast("error", t("handbook.notSaved"), err.message);
    },
  });
}

function HandbookEditor({ company, handbook, onDone }: { company: Company; handbook: CompanyHandbook; onDone: () => void }) {
  const latest = handbook.versions[0] ?? null;
  const [body, setBody] = useState(latest?.body ?? "");
  const [note, setNote] = useState("");
  const save = useSaveHandbook(company, onDone);
  const chars = [...body.trimEnd()].length;
  const tooLong = chars > handbook.max_chars;
  const noteTooLong = [...note.trim()].length > handbook.note_max_chars;
  const unchanged = body.trimEnd() === (latest?.body ?? "");

  return (
    <form
      className="handbook-editor"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate({ body, note: note.trim() || null, base: latest?.version ?? null });
      }}
    >
      <Field label={t("handbook.bodyLabel")} hint={t("handbook.bodyHint")} error={tooLong ? t("handbook.tooLong", { max: formatInt(handbook.max_chars) }) : undefined}>
        {(p) => <textarea className="textarea handbook-textarea" rows={14} value={body} onChange={(e) => setBody(e.target.value)} placeholder={t("handbook.placeholder")} data-autofocus {...p} />}
      </Field>
      <p className={cx("faint", "handbook-count", tooLong && "is-over")}>{t("handbook.charCount", { count: formatInt(chars), max: formatInt(handbook.max_chars) })}</p>
      <Field label={t("handbook.noteLabel")} optional error={noteTooLong ? t("handbook.noteTooLong", { max: handbook.note_max_chars }) : undefined}>
        {(p) => <input className="input" value={note} onChange={(e) => setNote(e.target.value)} placeholder={t("handbook.notePlaceholder")} {...p} />}
      </Field>
      <div className="handbook-actions">
        <Button onClick={onDone} disabled={save.isPending}>
          {t("common.cancel")}
        </Button>
        <Button type="submit" variant="primary" busy={save.isPending} disabled={tooLong || noteTooLong || unchanged}>
          {latest ? t("handbook.saveVersion", { version: latest.version + 1 }) : t("handbook.saveFirst")}
        </Button>
      </div>
    </form>
  );
}

function HandbookHistory({ company, handbook }: { company: Company; handbook: CompanyHandbook }) {
  const [open, setOpen] = useState<number | null>(null);
  const [restoring, setRestoring] = useState<HandbookVersion | null>(null);
  const latest = handbook.versions[0];
  const restore = useSaveHandbook(company, () => setRestoring(null));

  return (
    <div className="handbook-history">
      <h3>{t("handbook.historyTitle")}</h3>
      <ol className="handbook-versions">
        {handbook.versions.map((v, i) => {
          const previous = handbook.versions[i + 1];
          const lines = diffLines(previous?.body ?? "", v.body);
          const counts = diffCounts(lines);
          const isOpen = open === v.version;
          return (
            <li key={v.version}>
              <div className="handbook-version-row">
                <span>
                  <strong>{t("handbook.versionN", { version: v.version })}</strong>
                  {v === latest && <span className="badge handbook-badge">{t("handbook.inUse")}</span>}
                  <br />
                  <span className="faint">
                    {t("handbook.byWhen", { author: v.author, when: formatRelative(v.created_at) })}
                    {" · "}
                    {v.body.trim() === "" ? t("handbook.clearedMark") : t("handbook.changes", { added: counts.added, removed: counts.removed })}
                  </span>
                  {v.note && <span className="handbook-note selectable">{v.note}</span>}
                </span>
                <span className="row-actions">
                  <Button size="sm" onClick={() => setOpen(isOpen ? null : v.version)} aria-expanded={isOpen}>
                    {isOpen ? t("handbook.hideChanges") : t("handbook.showChanges")}
                  </Button>
                  {v !== latest && v.body !== latest?.body && (
                    <Button size="sm" icon={RotateCcw} onClick={() => setRestoring(v)}>
                      {t("handbook.restore")}
                    </Button>
                  )}
                </span>
              </div>
              {isOpen && (
                <pre className="handbook-diff selectable" aria-label={t("handbook.diffLabel", { version: v.version })}>
                  {lines.length === 0 && <span className="faint">{t("handbook.diffEmpty")}</span>}
                  {lines.map((l, k) => (
                    <span key={k} className={cx("handbook-diff-line", `is-${l.kind}`)}>
                      <span aria-hidden>{l.kind === "added" ? "+ " : l.kind === "removed" ? "- " : "  "}</span>
                      <span className="sr-only">{l.kind === "added" ? t("handbook.added") : l.kind === "removed" ? t("handbook.removed") : ""}</span>
                      {l.text}
                      {"\n"}
                    </span>
                  ))}
                </pre>
              )}
            </li>
          );
        })}
      </ol>
      <ConfirmDialog
        open={restoring !== null}
        onClose={() => setRestoring(null)}
        onConfirm={() => restoring && restore.mutate({ body: restoring.body, note: t("handbook.restoredNote", { version: restoring.version }), base: latest?.version ?? null })}
        title={t("handbook.restoreTitle", { version: restoring?.version ?? 0 })}
        confirmLabel={t("handbook.restore")}
        busy={restore.isPending}
      >
        <p>{t("handbook.restoreBody", { version: restoring?.version ?? 0, next: (latest?.version ?? 0) + 1 })}</p>
      </ConfirmDialog>
    </div>
  );
}

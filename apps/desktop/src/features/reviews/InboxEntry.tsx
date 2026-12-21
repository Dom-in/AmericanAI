import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Eye, MessageSquarePlus } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { RiskMark } from "@/components/work";
import { Badge, Button, ErrorState, Spinner } from "@/components/ui";
import { reviewInboxApi, type DiffFile, type InboxItem } from "@/lib/api-review-inbox";
import { undoApi, type FileDiff } from "@/lib/api-undo";
import { queryKeys } from "@/lib/events";
import { CHANGE_TONE, UNDO_KEY, changeLabel, noDiffText, shownDiff } from "@/lib/undo";
import "@/features/undo/undo.css";
import { formatRelative } from "@/lib/format";
import { formatNumber, t as tt } from "@/lib/i18n";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { ApprovalCard } from "./ApprovalCard";
import { ReviewCard } from "./ReviewCard";
import { cleanComments, reasonText, type ReviewComment } from "./inbox-logic";

/** One inbox item: why it ranks where it does, what it changed, and the usual decision card. */
export function InboxEntry({ item, onStep }: { item: InboxItem; onStep: (from: HTMLElement, delta: number) => void }) {
  const client = useQueryClient();
  const [comments, setComments] = useState<ReviewComment[]>([]);
  const seen = useMutation({
    mutationFn: () => reviewInboxApi.markSeen(item.key, item.fingerprint),
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.reviews }),
  });
  return (
    <div className="inbox-entry stack">
      {/* A held call is decided on its exact arguments, so its card leads; the rank explains it. */}
      {item.approval && <ApprovalCard view={item.approval} fingerprint={item.fingerprint} onStep={onStep} />}
      <InboxRisk item={item} onMarkSeen={() => seen.mutate()} busy={seen.isPending} />
      {seen.error && <ErrorState compact error={seen.error} title={tt("reviewInbox.markSeenFailed")} />}
      {/* What the employee handed in comes before the files it changed. */}
      {item.review && <ReviewCard view={item.review} fingerprint={item.fingerprint} comments={comments} onSentBack={() => setComments([])} />}
      <InboxFiles item={item} comments={item.kind === "work_review" ? comments : null} onComments={setComments} />
    </div>
  );
}

/** The risk level; "unknown" while an AI app's files could not be read, unless what is known is already high. */
export function InboxRiskMark({ item }: { item: InboxItem }) {
  const known = item.risk.level === "high" || item.risk.level === "critical";
  if (item.diff.files_unknown && !known) return <Badge tone="warn">{tt("reviewInbox.riskUnknown")}</Badge>;
  return <RiskMark risk={item.risk.level} />;
}

/** The rank, every reason with its points, the run report's checks, and the seen state. */
export function InboxRisk({ item, onMarkSeen, busy = false }: { item: InboxItem; onMarkSeen?: () => void; busy?: boolean }) {
  const { risk, report } = item;
  return (
    <section className="inbox-risk" aria-label={tt("reviewInbox.whyTitle")}>
      <header className="inbox-risk-head">
        <InboxRiskMark item={item} />
        {item.seen === "unseen" && <Badge tone="accent">{tt("reviewInbox.seen.unseen")}</Badge>}
        {item.seen === "seen" && <Badge>{tt("reviewInbox.seen.seen", { when: item.seen_at ? formatRelative(item.seen_at) : "" })}</Badge>}
        {item.seen === "changed_since_seen" && <Badge tone="warn">{tt("reviewInbox.seen.changed")}</Badge>}
        <span className="inbox-risk-spacer" />
        {item.seen !== "seen" && onMarkSeen && (
          <Button size="sm" variant="ghost" icon={Eye} onClick={onMarkSeen} busy={busy}>
            {tt("reviewInbox.markSeen")}
          </Button>
        )}
      </header>
      {item.seen === "changed_since_seen" && <p className="tone-warn">{tt("reviewInbox.changedBody")}</p>}
      {report && (
        <p className="muted">
          {tt("reviewInbox.report", { passed: formatNumber(report.checks_passed), failed: formatNumber(report.checks_failed), unknown: formatNumber(report.checks_unknown) })}{" "}
          <Link to={`/agents/${report.run_id}`} className="link-btn">
            {tt("reviewInbox.readReport")}
          </Link>
        </p>
      )}
      {report?.contradicted_claims.map((quote, i) => (
        <p key={i} className="tone-warn selectable">
          {tt("reviewInbox.contradicted", { quote })}
        </p>
      ))}
      {item.problems.map((p, i) => (
        <p key={i} className="tone-danger selectable">
          {tt("reviewInbox.problem", { problem: p })}
        </p>
      ))}
      {/* High risk explains itself; for the rest the reasons are one click away. */}
      <MoreOptions label={tt("reviewInbox.whyTitle")} startOpen={risk.level === "high" || risk.level === "critical"}>
        <div className="inbox-why">
          {risk.reasons.length === 0 ? (
            <p className="muted">{tt("reviewInbox.noReasons")}</p>
          ) : (
            <ul className="inbox-reasons">
              {risk.reasons.map((r, i) => (
                <li key={i}>{reasonText(r)}</li>
              ))}
            </ul>
          )}
          <p className="faint">
            <span className="num">{tt("reviewInbox.score", { score: formatNumber(risk.score) })}</span>. {tt("reviewInbox.rankRule")}
          </p>
        </div>
      </MoreOptions>
    </section>
  );
}

/**
 * The changed files with their size and sensitive kind; each diff comes with the file (an AI
 * app's files, read with git) or loads from the undo snapshots when opened. With `comments` (handed-in work), the owner can comment on files
 * and on the whole; the comments are sent back together when the work is sent back.
 */
export function InboxFiles({ item, comments, onComments }: { item: InboxItem; comments: readonly ReviewComment[] | null; onComments: (next: ReviewComment[]) => void }) {
  const [open, setOpen] = useState<string | null>(null);
  const [draft, setDraft] = useState<{ path: string | null; text: string } | null>(null);
  const { files } = item.diff;
  const fileKey = (f: DiffFile) => `${f.run_id}:${f.path}`;
  const save = () => {
    if (draft && comments && draft.text.trim()) onComments([...comments, { path: draft.path, text: draft.text }]);
    setDraft(null);
  };
  const written = comments ? cleanComments(comments) : [];

  return (
    <section className="inbox-files" aria-label={tt("reviewInbox.files")}>
      <h3>{item.diff.lines_changed === null ? tt("reviewInbox.files") : tt("reviewInbox.filesWithLines", { lines: formatNumber(item.diff.lines_changed) })}</h3>
      {item.diff.files_unknown && <p className="tone-warn">{tt("reviewInbox.filesUnknown")}</p>}
      {item.diff.files_by_size > 0 && <p className="faint">{tt("reviewInbox.filesBySize", { count: formatNumber(item.diff.files_by_size) })}</p>}
      {files.length === 0 && !item.diff.files_unknown && <p className="muted">{tt("reviewInbox.noFiles")}</p>}
      {files.length > 0 && (
        <ul className="fact-list">
          {files.map((f) => (
            <li key={fileKey(f)}>
              <span className="truncate">
                <Badge tone={CHANGE_TONE[f.kind]}>{changeLabel(f.kind)}</Badge> <span className="mono selectable">{f.path}</span>
              </span>
              <span className="row-actions">
                {f.sensitive && <Badge tone="warn">{tt(`reviewInbox.sensitive.${f.sensitive}`)}</Badge>}
                <span className="faint num">{f.lines_changed === null ? tt("reviewInbox.unmeasured") : tt("reviewInbox.lines", { lines: formatNumber(f.lines_changed) })}</span>
                <Button size="sm" variant="ghost" onClick={() => setOpen(open === fileKey(f) ? null : fileKey(f))} aria-expanded={open === fileKey(f)}>
                  {open === fileKey(f) ? tt("reviewInbox.hideDiff") : tt("reviewInbox.showDiff")}
                </Button>
                {comments && (
                  <Button size="sm" variant="ghost" icon={MessageSquarePlus} onClick={() => setDraft({ path: f.path, text: "" })}>
                    {tt("reviewInbox.comment")}
                  </Button>
                )}
              </span>
              {open === fileKey(f) && <FileDiffView file={f} />}
            </li>
          ))}
        </ul>
      )}
      {comments && (
        <div className="inbox-comments stack">
          {written.length > 0 && (
            <ul className="inbox-comment-list">
              {comments.map((c, i) =>
                c.text.trim() ? (
                  <li key={i}>
                    <span className="selectable">
                      {c.path ? <span className="mono">{c.path}: </span> : null}
                      {c.text}
                    </span>
                    <Button size="sm" variant="ghost" onClick={() => onComments(comments.filter((_, j) => j !== i))}>
                      {tt("reviewInbox.removeComment")}
                    </Button>
                  </li>
                ) : null,
              )}
            </ul>
          )}
          {draft ? (
            <label className="approval-reason">
              <span>{draft.path ? tt("reviewInbox.commentOn", { path: draft.path }) : tt("reviewInbox.generalComment")}</span>
              <textarea className="textarea" rows={2} value={draft.text} autoFocus onChange={(e) => setDraft({ ...draft, text: e.target.value })} />
              <span className="approval-actions">
                <Button size="sm" variant="ghost" onClick={() => setDraft(null)}>
                  {tt("common.back")}
                </Button>
                <Button size="sm" variant="primary" onClick={save} why={!draft.text.trim() && tt("whyOff.write")}>
                  {tt("reviewInbox.addComment")}
                </Button>
              </span>
            </label>
          ) : (
            <span>
              <Button size="sm" icon={MessageSquarePlus} onClick={() => setDraft({ path: null, text: "" })}>
                {tt("reviewInbox.generalComment")}
              </Button>{" "}
              {written.length > 0 && <span className="muted">{tt("reviewInbox.commentsPending", { count: formatNumber(written.length) })}</span>}
            </span>
          )}
        </div>
      )}
    </section>
  );
}

/** Why a file's change is not shown line by line. */
function noTextWhy(reason: string): string {
  if (reason === "leads out of the work folder") return tt("reviewInbox.diffLeadsOut");
  if (reason === "could not be read") return tt("reviewInbox.diffUnreadable");
  return noDiffText(reason);
}

/** One file's diff: the one that came with it, or the run's undo snapshots (the existing `undo_changes` command, shown as on the Undo screen). */
function FileDiffView({ file }: { file: DiffFile }) {
  if (file.diff) return <ShownDiff diff={file.diff} />;
  return <UndoDiffView file={file} />;
}

function ShownDiff({ diff }: { diff: FileDiff }) {
  if (diff.kind === "summary") return <p className="faint">{noTextWhy(diff.reason)}</p>;
  return <pre className="undo-diff mono selectable">{shownDiff(diff.unified) || tt("reviewInbox.diffEmpty")}</pre>;
}

function UndoDiffView({ file }: { file: DiffFile }) {
  const changes = useQuery({ queryKey: [...UNDO_KEY, "changes", file.run_id], queryFn: () => undoApi.changes(file.run_id) });
  if (changes.isPending) return <Spinner />;
  if (changes.error) return <ErrorState compact error={changes.error} title={tt("reviewInbox.diffFailed")} />;
  const change = changes.data.files.find((c) => c.file.rel_path === file.path);
  if (!change) return <p className="muted">{tt("reviewInbox.diffMissing")}</p>;
  return <ShownDiff diff={change.diff} />;
}

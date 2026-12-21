/** Writing an action, then looking at exactly what will run before approving it. */
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field } from "@/components/ui";
import { repoActionsApi, type RepoActionCheck, type RepoActionDraft, type RepoActionKind, type RepoActionView } from "@/lib/api-repo-actions";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { KINDS } from "./logic";

export interface ActionDialogProps {
  repositoryId: string;
  draft: RepoActionDraft;
  /** The action whose text this replaces. */
  replaces: RepoActionView | null;
  /** Another action is the setup script already. */
  hasSetup: boolean;
  onClose: () => void;
  onApproved: () => void;
}

export function ActionDialog({ repositoryId, draft: initial, replaces, hasSetup, onClose, onApproved }: ActionDialogProps) {
  const t = useT();
  const [draft, setDraft] = useState(initial);
  const [check, setCheck] = useState<RepoActionCheck | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const change = (part: Partial<RepoActionDraft>) => setDraft((d) => ({ ...d, ...part }));

  const attempt = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const look = (e: FormEvent) => {
    e.preventDefault();
    void attempt(async () => setCheck(await repoActionsApi.check(repositoryId, draft)));
  };
  const approve = (c: RepoActionCheck) =>
    attempt(async () => {
      const saved = await repoActionsApi.approve(repositoryId, c.draft, c.sha256, replaces?.id ?? null);
      toast("success", t("repoActions.approved", { name: saved.name }));
      onApproved();
    });

  if (check) {
    const d = check.draft;
    return (
      <Dialog
        key="review"
        open
        onClose={onClose}
        title={t("repoActions.reviewTitle", { name: d.name })}
        footer={
          <>
            <Button
              variant="ghost"
              data-autofocus
              onClick={() => {
                setCheck(null);
                setError(null);
              }}
            >
              {t("repoActions.back")}
            </Button>
            <Button variant="primary" busy={busy} why={check.refused !== null && t("whyOff.above")} onClick={() => void approve(check)}>
              {t("repoActions.approve")}
            </Button>
          </>
        }
      >
        <div className="ra-review">
          <p>{t("repoActions.reviewBody")}</p>
          <pre className="ra-output selectable">{d.command}</pre>
          <dl className="dl">
            <dt>{t("repoActions.folder")}</dt>
            <dd>{d.working_directory ? <span className="mono">{d.working_directory}</span> : t("repoActions.topFolder")}</dd>
            <dt>{t("repoActions.limit")}</dt>
            <dd>{d.timeout_secs === null ? t("repoActions.untilStopped") : t("repoActions.minutes", { count: Math.ceil(d.timeout_secs / 60) })}</dd>
            {check.pinned_files.length > 0 && (
              <>
                <dt>{t("repoActions.files")}</dt>
                <dd>
                  <span className="mono">{check.pinned_files.map((p) => p.path).join(", ")}</span>
                  <div className="muted">{t("repoActions.filesNote")}</div>
                </dd>
              </>
            )}
          </dl>
          {check.refused !== null ? (
            <p className="field-error" role="alert">
              {t("repoActions.refused", { reason: check.refused })}
            </p>
          ) : (
            <>
              {check.unusual && <p className="ra-warn">{t("repoActions.unusual")}</p>}
              <p className="ra-note">{t("repoActions.power")}</p>
              <p className="ra-note">{t("repoActions.taskFiles")}</p>
            </>
          )}
          {error && (
            <p className="field-error" role="alert">
              {error}
            </p>
          )}
        </div>
      </Dialog>
    );
  }

  const minutes = draft.timeout_secs === null ? "" : String(Math.ceil(draft.timeout_secs / 60));
  return (
    <Dialog key="form" open onClose={onClose} title={replaces ? t("repoActions.editTitle", { name: replaces.name }) : t("repoActions.addTitle")}>
      <form className="ra-form" onSubmit={look}>
        <Field label={t("repoActions.kindLabel")}>
          {(p) => (
            <select {...p} className="select" value={draft.kind} onChange={(e) => change({ kind: e.currentTarget.value as RepoActionKind })}>
              {KINDS.filter((k) => k !== "setup" || !hasSetup).map((k) => (
                <option key={k} value={k}>
                  {t(`repoActions.kindLong.${k}`)}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("repoActions.name")}>{(p) => <input {...p} className="input" maxLength={80} value={draft.name} onChange={(e) => change({ name: e.currentTarget.value })} />}</Field>
        <Field label={t("repoActions.command")} hint={t("repoActions.commandHint")}>
          {(p) => <textarea {...p} className="textarea mono" rows={3} spellCheck={false} value={draft.command} onChange={(e) => change({ command: e.currentTarget.value })} />}
        </Field>
        <details className="ra-more">
          <summary>{t("repoActions.more")}</summary>
          <Field label={t("repoActions.folder")} hint={t("repoActions.folderHint")} optional>
            {(p) => <input {...p} className="input mono" value={draft.working_directory ?? ""} onChange={(e) => change({ working_directory: e.currentTarget.value || null })} />}
          </Field>
          {draft.kind !== "server" && (
            <Field label={t("repoActions.limitMinutes")} hint={t("repoActions.limitHint")} optional>
              {(p) => <input {...p} className="input" type="number" min={1} max={120} value={minutes} onChange={(e) => change({ timeout_secs: e.currentTarget.value ? Math.round(Number(e.currentTarget.value)) * 60 : null })} />}
            </Field>
          )}
        </details>
        {error && (
          <p className="field-error" role="alert">
            {error}
          </p>
        )}
        <div className="ra-form-actions">
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button type="submit" variant="primary" busy={busy} disabled={!draft.name.trim() || !draft.command.trim()}>
            {t("repoActions.next")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

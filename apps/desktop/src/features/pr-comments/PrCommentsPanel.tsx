/**
 * "Turn review comments into tasks" for one repository: the switch, whose
 * comments count, the limit, and where each open pull request stands. Saved
 * on its own. Mount it only for repositories employees work on.
 */
import { Save } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Button, Field, Panel, Status, Switch, type Tone } from "@/components/ui";
import { prCommentsApi, type PrCommentSettings, type PrCommentStatus } from "@/lib/api-pr-comments";
import { formatRelative } from "@/lib/format";
import { plural, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { Loaded, useAdapterLoad } from "../repositories/common";
import { MAX_TASKS, MIN_TASKS, badLogin, draftOf, isDirty, parseLogins, prState, settingsOf, validMax, type PrState } from "./logic";
import "./pr-comments.css";

export interface PrCommentsPanelProps {
  repositoryId: string;
  /** Employee id to name. */
  employees: ReadonlyMap<string, string>;
  /** A repository on a Forgejo server: the texts name Forgejo. */
  forgejo?: boolean;
}

export function PrCommentsPanel({ repositoryId, employees, forgejo = false }: PrCommentsPanelProps) {
  const t = useT();
  const { load, reload, set } = useAdapterLoad(() => prCommentsApi.settings(repositoryId), `pr-comments:${repositoryId}`);
  return (
    <Panel title={t("prComments.title")}>
      <Loaded load={load} title={t("prComments.loadFailed")} onRetry={reload} lines={2}>
        {(saved) => (
          <>
            <PrCommentsForm key={JSON.stringify(saved)} repositoryId={repositoryId} forgejo={forgejo} saved={saved} onSaved={set} />
            {saved.enabled && <PrCommentsStatus repositoryId={repositoryId} employees={employees} />}
          </>
        )}
      </Loaded>
    </Panel>
  );
}

export function PrCommentsForm({ repositoryId, forgejo = false, saved, onSaved }: { repositoryId: string; forgejo?: boolean; saved: PrCommentSettings; onSaved: (s: PrCommentSettings) => void }) {
  const t = useT();
  /** The texts that name the server. */
  const k = (key: "body" | "whoHint" | "noLogin" | "badLogin") => (forgejo ? (`prComments.forgejo.${key}` as const) : (`prComments.${key}` as const));
  const [draft, setDraft] = useState(() => draftOf(saved));
  const [busy, setBusy] = useState(false);
  const logins = parseLogins(draft.reviewers);
  const bad = badLogin(logins);
  const loginError = bad ? t(k("badLogin"), { login: bad }) : draft.enabled && logins.length === 0 ? t(k("noLogin")) : null;
  const maxError = validMax(draft.max) ? null : t("prComments.maxError", { min: MIN_TASKS, max: MAX_TASKS });
  const dirty = isDirty(draft, saved);

  const save = async () => {
    setBusy(true);
    try {
      const after = await prCommentsApi.save(repositoryId, settingsOf(draft));
      toast("success", t(after.enabled ? "prComments.on" : "prComments.off"));
      onSaved(after);
    } catch (e) {
      toast("error", t("prComments.saveFailed"), e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <div className="rp-form">
        <Switch checked={draft.enabled} onChange={(enabled) => setDraft({ ...draft, enabled })} label={t("prComments.switch")} />
        <p className="muted">{t(k("body"))}</p>
        {draft.enabled && (
          <>
            <Field label={t("prComments.who")} hint={t(k("whoHint"))} error={loginError}>
              {(p) => <input {...p} className="input" value={draft.reviewers} autoComplete="off" spellCheck={false} onChange={(e) => setDraft({ ...draft, reviewers: e.currentTarget.value })} />}
            </Field>
            <Field label={t("prComments.max")} hint={t("prComments.maxHint")} error={maxError}>
              {(p) => <input {...p} className="input rp-num-input" type="number" min={MIN_TASKS} max={MAX_TASKS} step={1} value={Number.isNaN(draft.max) ? "" : draft.max} onChange={(e) => setDraft({ ...draft, max: e.currentTarget.valueAsNumber })} />}
            </Field>
            <p className="muted">{t("prComments.cost")}</p>
          </>
        )}
      </div>
      {dirty && (
        <div className="rp-actions">
          <Button variant="ghost" disabled={busy} onClick={() => setDraft(draftOf(saved))}>
            {t("repositories.discard")}
          </Button>
          <Button variant="primary" icon={Save} disabled={Boolean(loginError || maxError)} busy={busy} onClick={() => void save()}>
            {t("prComments.save")}
          </Button>
        </div>
      )}
    </>
  );
}

function PrCommentsStatus({ repositoryId, employees }: PrCommentsPanelProps) {
  const t = useT();
  const { load, reload } = useAdapterLoad(() => prCommentsApi.status(repositoryId), `pr-comments-status:${repositoryId}`);
  return (
    <Loaded load={load} title={t("prComments.statusFailed")} onRetry={reload} lines={2}>
      {(items) => <PrCommentsList items={items} employees={employees} />}
    </Loaded>
  );
}

const TONES: Record<PrState, Tone> = { needsYou: "warn", error: "danger", notChecked: "neutral", hasTask: "accent", quiet: "neutral" };

export function PrCommentsList({ items, employees }: { items: readonly PrCommentStatus[]; employees: ReadonlyMap<string, string> }) {
  const t = useT();
  if (items.length === 0) return <p className="muted prc-empty">{t("prComments.noPrs")}</p>;
  const label = (s: PrCommentStatus): string => {
    switch (prState(s)) {
      case "needsYou":
        return plural("prComments.needsYou", s.left_to_owner);
      case "error":
        return t("prComments.checkFailed");
      case "notChecked":
        return t("prComments.notChecked");
      case "hasTask":
        return plural("prComments.tasks", s.fix_tasks);
      case "quiet":
        return t("prComments.quiet");
    }
  };
  return (
    <ul className="prc-list">
      {items.map((s) => (
        <li key={s.pr_number}>
          <span className="prc-name">
            #{s.pr_number} {employees.get(s.employee_id)}
          </span>
          <Status tone={TONES[prState(s)]}>{label(s)}</Status>
          {s.last_task && (
            <Link to={`/tasks/${s.last_task}`} className="link-btn">
              {t("prComments.openTask")}
            </Link>
          )}
          {s.last_checked_at && <span className="faint">{t("prComments.checked", { when: formatRelative(s.last_checked_at) })}</span>}
          {s.last_error && <span className="muted prc-error">{s.last_error}</span>}
        </li>
      ))}
    </ul>
  );
}

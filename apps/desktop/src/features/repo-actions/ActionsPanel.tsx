/**
 * A repository's actions: commands the owner approved word for word and runs
 * with one click, in the repository's own folder or a task's copy of it.
 * Self-contained: give it the repository's id and name.
 */
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Pencil, Play, Plus, RefreshCw, Square, Trash2 } from "lucide-react";
import { useId, useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, IconButton, Panel, Skeleton, Status, cx } from "@/components/ui";
import { repoActionsApi, type RepoActionDraft, type RepoActionRun, type RepoActionsView, type RepoActionView, type RepoFolderChange } from "@/lib/api-repo-actions";
import type { TaskId } from "@/lib/api";
import { formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { ActionDialog } from "./ActionDialog";
import { RunView } from "./RunView";
import { draftOf, emptyDraft, runningIn, setupMissing, statusKey, statusTone } from "./logic";
import "./repo-actions.css";

export interface ActionsPanelProps {
  repositoryId: string;
  repositoryName: string;
  /** Only this task's folder: its runs, and nothing starts anywhere else. */
  taskId?: TaskId;
  /** Something was started, stopped or changed here. */
  onChanged?: () => void;
}

/** Every reading of a repository's actions, for all folders or one task's. */
const actionsKey = (repositoryId: string) => ["repo-actions", repositoryId] as const;

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function ActionsPanel({ repositoryId, repositoryName, taskId, onChanged }: ActionsPanelProps) {
  const t = useT();
  const view = useQuery({
    queryKey: [...actionsKey(repositoryId), taskId ?? null],
    queryFn: () => repoActionsApi.list(repositoryId, taskId),
    refetchInterval: (q) => (q.state.data?.runs.some((r) => r.status === "running") ? 2000 : false),
  });
  if (view.isPending) return <Skeleton lines={4} />;
  if (view.error) return <ErrorState compact error={view.error} title={t("repoActions.loadFailed")} onRetry={() => void view.refetch()} />;
  return <ActionsBody key={`${repositoryId}/${taskId ?? ""}`} view={view.data} repositoryName={repositoryName} onlyTask={taskId ?? null} onChanged={onChanged} />;
}

/** The dialog: a new or changed text, and the action it replaces. */
interface Editing {
  draft: RepoActionDraft;
  replaces: RepoActionView | null;
}

interface BodyProps {
  view: RepoActionsView;
  repositoryName: string;
  onlyTask: TaskId | null;
  onChanged: (() => void) | undefined;
}

function ActionsBody({ view, repositoryName, onlyTask, onChanged }: BodyProps) {
  const t = useT();
  const client = useQueryClient();
  const folderId = useId();
  const [editing, setEditing] = useState<Editing | null>(null);
  const [removing, setRemoving] = useState<RepoActionView | null>(null);
  /** An action about to run in a task's folder, and that folder's changes as shown. */
  const [confirming, setConfirming] = useState<{ action: RepoActionView; changes: RepoFolderChange[] } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [chosen, setChosen] = useState(onlyTask ?? "");
  const [openRun, setOpenRun] = useState<string | null>(null);

  // A task whose folder is gone falls back to the repository's own.
  const folder = view.work_folders.find((f) => f.task_id === chosen) ?? null;
  const taskId = folder?.task_id ?? null;
  const refresh = () => {
    onChanged?.();
    return client.invalidateQueries({ queryKey: actionsKey(view.repository_id) });
  };

  const act = async (id: string, failed: string, work: () => Promise<unknown>) => {
    setBusy(id);
    try {
      await work();
    } catch (e) {
      toast("error", failed, message(e));
    } finally {
      setBusy(null);
      void refresh();
    }
  };
  const start = (a: RepoActionView, changes: readonly RepoFolderChange[]) =>
    act(a.id, t("repoActions.notStarted", { name: a.name }), async () => {
      const confirmed = changes.map(({ path, sha256 }) => ({ path, sha256 }));
      setOpenRun((await repoActionsApi.run(a.id, a.sha256, taskId, confirmed)).id);
      setConfirming(null);
    });
  // In a task's folder, everything the employee left there runs: it is shown first.
  const press = (a: RepoActionView) =>
    taskId === null
      ? void start(a, [])
      : void act(a.id, t("repoActions.notStarted", { name: a.name }), async () => {
          const changes = await repoActionsApi.folderChanges(view.repository_id, taskId);
          if (changes.length === 0) {
            setOpenRun((await repoActionsApi.run(a.id, a.sha256, taskId, [])).id);
          } else {
            setConfirming({ action: a, changes });
          }
        });
  const stop = (r: RepoActionRun) => act(r.action_id ?? r.id, t("repoActions.notStopped", { name: r.name }), () => repoActionsApi.stop(r.id));
  const remove = (a: RepoActionView) =>
    act(a.id, t("repoActions.notRemoved", { name: a.name }), async () => {
      await repoActionsApi.remove(a.id);
      setRemoving(null);
    });

  if (!view.has_clone) {
    return (
      <EmptyState compact title={t("repoActions.noClone")}>
        {t("repoActions.noCloneBody")}
      </EmptyState>
    );
  }

  // Asked for one task's folder: never fall back to the repository's own.
  if (onlyTask !== null && taskId === null) return <p className="muted">{t("repoActions.folderNotUsable")}</p>;

  const setup = setupMissing(view.actions, view.runs, taskId);
  const full = view.actions.length >= view.max_actions;
  return (
    <div className="ra-stack">
      {view.actions.length === 0 ? (
        <EmptyState
          compact
          title={t("repoActions.empty")}
          actions={
            <Button variant="primary" icon={Plus} onClick={() => setEditing({ draft: emptyDraft(), replaces: null })}>
              {t("repoActions.add")}
            </Button>
          }
        >
          {t("repoActions.emptyBody")}
        </EmptyState>
      ) : (
        <>
          <p className="muted ra-intro">{t("repoActions.intro", { name: repositoryName })}</p>
          <div className="ra-toolbar">
            {onlyTask === null && view.work_folders.length > 0 && (
              <div className="ra-folder">
                <label htmlFor={folderId}>{t("repoActions.runIn")}</label>
                <select id={folderId} className="select" value={taskId ?? ""} onChange={(e) => setChosen(e.currentTarget.value)}>
                  <option value="">{t("repoActions.ownFolder")}</option>
                  {view.work_folders.map((f) => (
                    <option key={f.task_id} value={f.task_id}>
                      {t("repoActions.taskFolder", { task: f.task_title })}
                    </option>
                  ))}
                </select>
              </div>
            )}
            <Button size="sm" icon={Plus} why={full && t("whyOff.full")} onClick={() => setEditing({ draft: emptyDraft(), replaces: null })}>
              {t("repoActions.add")}
            </Button>
          </div>
          {setup && <p className="ra-note">{t("repoActions.setupFirst", { name: setup.name })}</p>}
          <ul className="ra-list">
            {view.actions.map((a) => {
              const running = runningIn(view.runs, a.id, taskId);
              return (
                <li key={a.id} className="ra-item">
                  <div className="ra-what">
                    <div className="ra-name">
                      <strong>{a.name}</strong>
                      <Badge>{t(`repoActions.kind.${a.kind}`)}</Badge>
                    </div>
                    <code className="ra-command">{a.command}</code>
                    {a.needs_approval && <p className="ra-warn">{a.needs_approval}</p>}
                  </div>
                  <div className="ra-buttons">
                    {running ? (
                      <Button size="sm" variant="danger" icon={Square} busy={busy === a.id} onClick={() => void stop(running)}>
                        {t("repoActions.stop")}
                      </Button>
                    ) : a.needs_approval && taskId === null ? (
                      <Button size="sm" onClick={() => setEditing({ draft: draftOf(a), replaces: a })}>
                        {t("repoActions.lookAgain")}
                      </Button>
                    ) : (
                      <Button size="sm" icon={Play} busy={busy === a.id} onClick={() => press(a)}>
                        {t("repoActions.run")}
                      </Button>
                    )}
                    <IconButton icon={Pencil} label={t("repoActions.edit", { name: a.name })} onClick={() => setEditing({ draft: draftOf(a), replaces: a })} />
                    <IconButton icon={Trash2} label={t("repoActions.remove", { name: a.name })} onClick={() => setRemoving(a)} />
                  </div>
                </li>
              );
            })}
          </ul>
        </>
      )}

      {view.suggestions.length > 0 && !full && (onlyTask === null || view.actions.length === 0) && (
        <Panel variant="plain" title={t("repoActions.found")}>
          <ul className="ra-list">
            {view.suggestions.map((s) => (
              <li key={s.command} className="ra-item">
                <code className="ra-command">{s.command}</code>
                <Button size="sm" icon={Plus} aria-label={t("repoActions.useFound", { command: s.command })} onClick={() => setEditing({ draft: s, replaces: null })}>
                  {t("repoActions.useThis")}
                </Button>
              </li>
            ))}
          </ul>
        </Panel>
      )}

      {onlyTask === null && <StartPoint view={view} busy={busy === "start-point"} onRefresh={() => void act("start-point", t("repoActions.startRefreshFailed"), () => repoActionsApi.refreshStartPoint(view.repository_id))} />}

      {view.runs.length > 0 && (
        <Panel variant="plain" title={t("repoActions.recent")}>
          <ul className="ra-runs">
            {view.runs.map((r) => {
              const folder = view.work_folders.find((f) => f.task_id === r.task_id);
              const open = openRun === r.id;
              return (
                <li key={r.id}>
                  <button type="button" className={cx("ra-run", open && "is-open")} aria-expanded={open} onClick={() => setOpenRun(open ? null : r.id)}>
                    <Status tone={statusTone(r)}>{t(statusKey(r))}</Status>
                    <span className="ra-run-name">{r.name}</span>
                    <span className="muted ra-run-where">{onlyTask !== null ? "" : r.task_id === null ? t("repoActions.ownFolder") : folder ? folder.task_title : t("repoActions.oldTask")}</span>
                    <span className="faint">{formatRelative(r.started_at)}</span>
                  </button>
                  {open && <RunView run={r} folders={view.work_folders} onChanged={() => void refresh()} />}
                </li>
              );
            })}
          </ul>
        </Panel>
      )}

      {editing && (
        <ActionDialog
          repositoryId={view.repository_id}
          draft={editing.draft}
          replaces={editing.replaces}
          hasSetup={view.actions.some((a) => a.kind === "setup" && a.id !== editing.replaces?.id)}
          onClose={() => setEditing(null)}
          onApproved={() => {
            setEditing(null);
            void refresh();
          }}
        />
      )}
      {confirming && folder && (
        <ConfirmDialog
          open
          title={t("repoActions.confirmTitle", { name: confirming.action.name })}
          confirmLabel={t("repoActions.confirmRun")}
          busy={busy === confirming.action.id}
          onClose={() => setConfirming(null)}
          onConfirm={() => void start(confirming.action, confirming.changes)}
        >
          <p>{t("repoActions.confirmBody", { task: folder.task_title })}</p>
          <p className="ra-note">{t("repoActions.confirmLimit")}</p>
          <ChangeList title={t("repoActions.groupRuns")} changes={confirming.changes.filter((c) => c.decides_what_runs)} />
          <ChangeList title={t("repoActions.groupOther")} changes={confirming.changes.filter((c) => !c.decides_what_runs)} />
        </ConfirmDialog>
      )}
      {removing && (
        <ConfirmDialog open danger title={t("repoActions.removeTitle", { name: removing.name })} confirmLabel={t("repoActions.removeConfirm")} busy={busy === removing.id} onClose={() => setRemoving(null)} onConfirm={() => void remove(removing)}>
          <p>{t("repoActions.removeBody")}</p>
        </ConfirmDialog>
      )}
    </div>
  );
}

/** Where new work folders start, and reading it again. */
function StartPoint({ view, busy, onRefresh }: { view: RepoActionsView; busy: boolean; onRefresh: () => void }) {
  const t = useT();
  return (
    <Panel variant="plain" title={t("repoActions.startTitle")}>
      <div className="ra-item">
        <div className="ra-what">
          {view.start_point ? (
            <p>
              {t("repoActions.startAt", {
                commit: view.start_point.commit.slice(0, 10),
                branch: view.start_point.branch,
                how: t(view.start_point.fetched ? "repoActions.startFetched" : "repoActions.startLocal"),
                when: formatRelative(view.start_point.recorded_at),
              })}
            </p>
          ) : (
            <p>{t(view.has_host ? "repoActions.startNoneHost" : "repoActions.startNone")}</p>
          )}
          {view.start_point_subject && <p className="ra-note">{t("repoActions.startSubject", { subject: view.start_point_subject })}</p>}
          {!view.has_host && view.start_point && <p className="ra-note">{t("repoActions.startNoHost")}</p>}
          {view.branch_moved && view.start_point && <p className="ra-warn">{t("repoActions.startMoved", { branch: view.start_point.branch })}</p>}
          <p className="ra-note">{t("repoActions.startHelp")}</p>
        </div>
        <div className="ra-buttons">
          <Button size="sm" icon={RefreshCw} busy={busy} onClick={onRefresh}>
            {t("repoActions.startRefresh")}
          </Button>
        </div>
      </div>
    </Panel>
  );
}

function ChangeList({ title, changes }: { title: string; changes: readonly RepoFolderChange[] }) {
  if (changes.length === 0) return null;
  return (
    <>
      <p className="ra-files-title">{title}</p>
      <ul className="ra-files">
        {changes.map((c) => (
          <li key={c.path} className="mono">
            {c.path}
          </li>
        ))}
      </ul>
    </>
  );
}

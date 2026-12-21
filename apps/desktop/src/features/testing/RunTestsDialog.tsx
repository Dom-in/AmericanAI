/**
 * Running a project's tests: one of its test commands the owner approved, in
 * the repository's own folder or a task's copy of it. Approving a new command
 * and confirming a task folder's changes are the repository's own dialogs.
 */
import { useQuery } from "@tanstack/react-query";
import { Play, Plus } from "lucide-react";
import { useId, useState } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, EmptyState, Skeleton } from "@/components/ui";
import { ActionDialog } from "@/features/repo-actions/ActionDialog";
import { ConfirmRun } from "@/features/repo-actions/ConfirmRun";
import { draftOf, emptyDraft } from "@/features/repo-actions/logic";
import { repoActionsApi, type RepoActionDraft, type RepoActionView, type RepoFolderChange } from "@/lib/api-repo-actions";
import { testRunsApi } from "@/lib/api-test-runs";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Where the tests should run, when it is known already. */
export interface TestPlace {
  repositoryId: string | null;
  taskId: string | null;
}

export function RunTestsDialog({ companyId, place, onClose, onStarted }: { companyId: string; place: TestPlace; onClose: () => void; onStarted: (runId: string) => void }) {
  const t = useT();
  const id = useId();
  const [chosen, setChosen] = useState(place.repositoryId);
  const repositories = useQuery({ queryKey: [...queryKeys.tasks, "test-repositories", companyId], queryFn: () => testRunsApi.repositories(companyId) });
  const repos = repositories.data ?? [];
  const repo = repos.find((r) => r.id === chosen) ?? repos[0];
  return (
    <Dialog open onClose={onClose} title={t("testRuns.runTitle")} description={t("testRuns.runBody")}>
      {repositories.error ? (
        <LoadProblem compact error={repositories.error} title={t("repoActions.loadFailed")} onRetry={() => void repositories.refetch()} />
      ) : repositories.isPending ? (
        <Skeleton lines={4} />
      ) : !repo ? (
        <EmptyState
          compact
          title={t("testRuns.noProject")}
          actions={
            <Link to="/repositories" className="btn btn-primary">
              <span>{t("testRuns.openRepositories")}</span>
            </Link>
          }
        >
          <p>{t("testRuns.noProjectBody")}</p>
        </EmptyState>
      ) : (
        <div className="test-run-body">
          {repos.length > 1 && (
            <div className="test-run-choice">
              <label htmlFor={id}>{t("testRuns.repository")}</label>
              <select id={id} className="select" value={repo.id} onChange={(e) => setChosen(e.currentTarget.value)}>
                {repos.map((r) => (
                  <option key={r.id} value={r.id}>
                    {r.name}
                  </option>
                ))}
              </select>
            </div>
          )}
          <TestCommands key={repo.id} repositoryId={repo.id} task={repo.id === place.repositoryId ? place.taskId : null} onStarted={onStarted} />
        </div>
      )}
    </Dialog>
  );
}

function TestCommands({ repositoryId, task, onStarted }: { repositoryId: string; task: string | null; onStarted: (runId: string) => void }) {
  const t = useT();
  const id = useId();
  const [folderOf, setFolderOf] = useState(task ?? "");
  const [editing, setEditing] = useState<{ draft: RepoActionDraft; replaces: RepoActionView | null } | null>(null);
  const [confirming, setConfirming] = useState<{ action: RepoActionView; changes: RepoFolderChange[] } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const read = useQuery({ queryKey: ["repo-actions", repositoryId], queryFn: () => repoActionsApi.list(repositoryId) });
  if (read.error) return <LoadProblem compact error={read.error} title={t("repoActions.loadFailed")} onRetry={() => void read.refetch()} />;
  if (read.isPending) return <Skeleton lines={3} />;
  const view = read.data;
  if (!view.has_clone)
    return (
      <EmptyState
        compact
        title={t("repoActions.noClone")}
        actions={
          <Link to="/repositories" className="btn btn-primary">
            <span>{t("testRuns.openRepositories")}</span>
          </Link>
        }
      >
        <p>{t("repoActions.noCloneBody")}</p>
      </EmptyState>
    );

  const folder = view.work_folders.find((f) => f.task_id === folderOf) ?? null;
  const taskId = folder?.task_id ?? null;
  const tests = view.actions.filter((a) => a.kind === "test");
  const found = view.suggestions.filter((s) => s.kind === "test");
  const full = view.actions.length >= view.max_actions;

  const attempt = async (a: RepoActionView, work: () => Promise<void>) => {
    setBusy(a.id);
    try {
      await work();
    } catch (e) {
      toast("error", t("repoActions.notStarted", { name: a.name }), failText(e));
      setConfirming(null);
      void read.refetch();
    } finally {
      setBusy(null);
    }
  };
  const start = (a: RepoActionView, changes: readonly RepoFolderChange[]) =>
    attempt(a, async () => {
      const confirmed = changes.map(({ path, sha256 }) => ({ path, sha256 }));
      onStarted((await repoActionsApi.run(a.id, a.sha256, taskId, confirmed)).id);
    });
  // What an employee left in a task's folder runs as the owner: they see it first.
  const press = (a: RepoActionView) =>
    taskId === null
      ? start(a, [])
      : attempt(a, async () => {
          const changes = await repoActionsApi.folderChanges(repositoryId, taskId);
          if (changes.length > 0) setConfirming({ action: a, changes });
          else onStarted((await repoActionsApi.run(a.id, a.sha256, taskId, [])).id);
        });

  return (
    <>
      {view.work_folders.length > 0 && (
        <div className="test-run-choice">
          <label htmlFor={id}>{t("repoActions.runIn")}</label>
          <select id={id} className="select" value={taskId ?? ""} onChange={(e) => setFolderOf(e.currentTarget.value)}>
            <option value="">{t("repoActions.ownFolder")}</option>
            {view.work_folders.map((f) => (
              <option key={f.task_id} value={f.task_id}>
                {t("repoActions.taskFolder", { task: f.task_title })}
              </option>
            ))}
          </select>
        </div>
      )}
      {task !== null && !view.work_folders.some((f) => f.task_id === task) && <p className="muted">{t("testRuns.taskFolderGone")}</p>}
      {tests.length === 0 && <p>{t("testRuns.noCommand")}</p>}
      {tests.length + found.length > 0 && (
        <ul className="test-run-commands">
          {tests.map((a) => (
            <li key={a.id}>
              <div>
                <strong>{a.name}</strong>
                <code>{a.command}</code>
                {a.needs_approval && <p className="muted">{a.needs_approval}</p>}
              </div>
              {a.needs_approval && taskId === null ? (
                <Button size="sm" onClick={() => setEditing({ draft: draftOf(a), replaces: a })}>
                  {t("repoActions.lookAgain")}
                </Button>
              ) : (
                <Button size="sm" variant="primary" icon={Play} busy={busy === a.id} disabled={busy !== null} onClick={() => void press(a)}>
                  {t("repoActions.run")}
                </Button>
              )}
            </li>
          ))}
          {!full &&
            found.map((s) => (
              <li key={s.command}>
                <div>
                  <code>{s.command}</code>
                </div>
                <Button size="sm" icon={Plus} aria-label={t("repoActions.useFound", { command: s.command })} onClick={() => setEditing({ draft: s, replaces: null })}>
                  {t("repoActions.useThis")}
                </Button>
              </li>
            ))}
        </ul>
      )}
      {!full && (
        <div>
          <Button size="sm" variant={tests.length + found.length === 0 ? "primary" : "ghost"} icon={Plus} onClick={() => setEditing({ draft: emptyDraft("test"), replaces: null })}>
            {t("testRuns.addCommand")}
          </Button>
        </div>
      )}
      {editing && (
        <ActionDialog
          repositoryId={repositoryId}
          draft={editing.draft}
          replaces={editing.replaces}
          hasSetup={view.actions.some((a) => a.kind === "setup" && a.id !== editing.replaces?.id)}
          onClose={() => setEditing(null)}
          onApproved={() => {
            setEditing(null);
            void read.refetch();
          }}
        />
      )}
      {confirming && folder && (
        <ConfirmRun
          name={confirming.action.name}
          task={folder.task_title}
          changes={confirming.changes}
          busy={busy === confirming.action.id}
          onClose={() => setConfirming(null)}
          onConfirm={() => void start(confirming.action, confirming.changes)}
        />
      )}
    </>
  );
}

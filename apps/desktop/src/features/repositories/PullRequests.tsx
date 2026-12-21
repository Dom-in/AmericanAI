/** Pull requests prepared from finished work: what is in them, and the button that opens them. */
import { useState } from "react";
import { GitPullRequest } from "lucide-react";
import { Disclosure } from "@/components/Disclosure";
import { Button, ErrorState, Panel, Status } from "@/components/ui";
import { plural, useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { useAdapterLoad } from "./common";
import { openErrorText, problemText } from "./pullRequestText";
import type { PreparedPullRequest, RepositoriesApi } from "./types";
import "./repositories.css";

export interface PullRequestsProps {
  api: Pick<RepositoriesApi, "openPullRequest">;
  load: () => Promise<PreparedPullRequest[]>;
  /** Read again when it changes. */
  loadKey: string;
  onOpened?: ((pr: PreparedPullRequest) => void) | undefined;
  /** Leads to the task; left out on the task itself. */
  onOpenTask?: ((taskId: string) => void) | undefined;
}

export function PullRequests({ api, load: fetch, loadKey, onOpened, onOpenTask }: PullRequestsProps) {
  const t = useT();
  const { load, reload } = useAdapterLoad(fetch, loadKey);
  if (load.status === "loading") return null;
  if (load.status === "error") return <ErrorState compact error={load.error} title={t("pullRequests.loadFailed")} onRetry={reload} />;
  return (
    <PullRequestsBody
      api={api}
      all={load.data}
      onOpenTask={onOpenTask}
      onSettled={(pr) => {
        reload();
        if (pr) onOpened?.(pr);
      }}
    />
  );
}

/** Exported for tests. Opened ones are followed by the merge card and the branch table. */
export function PullRequestsBody({ api, all, onSettled, onOpenTask }: { api: PullRequestsProps["api"]; all: readonly PreparedPullRequest[]; onSettled: (opened: PreparedPullRequest | null) => void; onOpenTask?: PullRequestsProps["onOpenTask"] }) {
  const t = useT();
  const shown = all.filter((p) => p.state !== "open" || !p.tracked);
  if (shown.length === 0) return null;
  return (
    <Panel title={t("pullRequests.cardTitle")}>
      <div className="rp-stack">
        {shown.map((p) => (
          <PreparedCard key={p.id} api={api} pr={p} onSettled={onSettled} onOpenTask={onOpenTask} />
        ))}
      </div>
    </Panel>
  );
}

function PreparedCard({ api, pr, onSettled, onOpenTask }: { api: PullRequestsProps["api"]; pr: PreparedPullRequest; onSettled: (opened: PreparedPullRequest | null) => void; onOpenTask?: PullRequestsProps["onOpenTask"] }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const update = pr.pr_number !== null && !pr.closed && !pr.merged;
  const problem = problemText(pr);

  const open = async () => {
    setBusy(true);
    try {
      const done = await api.openPullRequest(pr.id, pr.head_commit);
      toast("success", t(update ? "pullRequests.updatedToast" : "pullRequests.openedToast", { number: done.pr_number ?? "" }));
      onSettled(done);
    } catch (e) {
      toast("error", t("pullRequests.openFailed"), openErrorText(e));
      onSettled(null);
    } finally {
      setBusy(false);
    }
  };

  const state = pr.state === "blocked" ? "blocked" : pr.state === "open" ? "open" : update ? "update" : "ready";
  return (
    <article className="cell-stack rp-pr">
      <header className="rp-pr-head">
        <div className="cell-stack">
          <strong className="selectable">{pr.title}</strong>
          <span className="muted">
            {t("pullRequests.into", { repository: pr.repository, branch: pr.base_branch })}
            {pr.employee && ` · ${pr.employee}`}
          </span>
        </div>
        {pr.state === "ready" && (
          <Button variant="primary" icon={GitPullRequest} busy={busy} onClick={() => void open()}>
            {t(update ? "pullRequests.update" : "pullRequests.open")}
          </Button>
        )}
      </header>
      <Status tone={state === "blocked" ? "danger" : state === "open" ? "ok" : "warn"}>{t(`pullRequests.state.${state}`)}</Status>
      {problem && <p className={pr.state === "blocked" ? "tone-danger selectable" : "tone-warn selectable"}>{problem}</p>}
      {pr.state === "blocked" && <p className="muted">{t("pullRequests.blockedHint")}</p>}
      <Disclosure inline title={plural("pullRequests.files", pr.files.length)}>
        <ul className="plain-list">
          {pr.files.map((f) => (
            <li key={f.path} className="selectable">
              <span className="mono">{f.path}</span>{" "}
              <span className="faint num">
                +{f.added} −{f.deleted}
              </span>
            </li>
          ))}
        </ul>
      </Disclosure>
      {pr.body && (
        <Disclosure inline title={t("pullRequests.text")}>
          <p className="prose selectable rp-pr-text">{pr.body}</p>
        </Disclosure>
      )}
      {(pr.pr_url?.startsWith("https://") || (pr.task_id && onOpenTask)) && (
        <span className="rp-toolbar-actions">
          {pr.pr_url?.startsWith("https://") && (
            <a href={pr.pr_url} title={pr.pr_url} target="_blank" rel="noreferrer noopener">
              {t("mergedDone.openLink")}
            </a>
          )}
          {pr.task_id && onOpenTask && (
            <button type="button" className="link-btn" onClick={() => onOpenTask(pr.task_id!)}>
              {t("pullRequests.toTask")}
            </button>
          )}
        </span>
      )}
    </article>
  );
}

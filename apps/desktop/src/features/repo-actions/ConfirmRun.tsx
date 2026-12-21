/** Before an action runs in a task's folder: every file there that differs from where the task started. */
import { ConfirmDialog } from "@/components/Dialog";
import type { RepoFolderChange } from "@/lib/api-repo-actions";
import { useT } from "@/lib/i18n";
import "./repo-actions.css";

export interface ConfirmRunProps {
  /** The action. */
  name: string;
  task: string;
  changes: readonly RepoFolderChange[];
  busy: boolean;
  onClose: () => void;
  onConfirm: () => void;
}

export function ConfirmRun({ name, task, changes, busy, onClose, onConfirm }: ConfirmRunProps) {
  const t = useT();
  return (
    <ConfirmDialog open title={t("repoActions.confirmTitle", { name })} confirmLabel={t("repoActions.confirmRun")} busy={busy} onClose={onClose} onConfirm={onConfirm}>
      <p>{t("repoActions.confirmBody", { task })}</p>
      <p className="ra-note">{t("repoActions.confirmLimit")}</p>
      <ChangeList title={t("repoActions.groupRuns")} changes={changes.filter((c) => c.decides_what_runs)} />
      <ChangeList title={t("repoActions.groupOther")} changes={changes.filter((c) => !c.decides_what_runs)} />
    </ConfirmDialog>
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

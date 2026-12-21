/** The files that differ from where the task started; choosing one shows what changed in it. */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { BackendReason } from "@/components/BackendReason";
import { LoadProblem } from "@/components/LoadProblem";
import { Badge, Skeleton, cx, type Tone } from "@/components/ui";
import { devWorkspacesApi, type DevWorkspace, type DevWorkspaceDetail, type WorkspaceChange, type WorkspaceFile } from "@/lib/api-dev-workspaces";
import { queryKeys } from "@/lib/events";
import { plural, useT } from "@/lib/i18n";
import { diffLines, refreshEvery } from "./logic";

const TONE: Record<WorkspaceChange, Tone> = { added: "ok", modified: "neutral", deleted: "danger", renamed: "neutral", conflict: "warn" };
/** A long list starts short; the rest is one click away. */
const FIRST = 100;

export function Changes({ companyId, detail }: { companyId: string; detail: DevWorkspaceDetail }) {
  const t = useT();
  const [open, setOpen] = useState<string | null>(null);
  const [all, setAll] = useState(false);
  const { files, unreported, workspace } = detail;
  const shown = all ? files : files.slice(0, FIRST);
  return (
    <>
      {files.length === 0 ? (
        <p className="muted">{t("development.noChanges")}</p>
      ) : (
        <ul className="dev-files">
          {shown.map((f) => {
            const isOpen = open === f.path;
            return (
              <li key={f.path}>
                <button type="button" className={cx("dev-file", isOpen && "is-open")} aria-expanded={isOpen} onClick={() => setOpen(isOpen ? null : f.path)}>
                  <Badge tone={TONE[f.change]}>{t(`development.change.${f.change}`)}</Badge>
                  <span className="mono dev-file-path">{f.old_path ? `${f.old_path} → ${f.path}` : f.path}</span>
                  {!f.committed && <span className="muted">{t("development.notCommitted")}</span>}
                </button>
                {isOpen && <FileDiff companyId={companyId} workspace={workspace} file={f} />}
              </li>
            );
          })}
        </ul>
      )}
      {shown.length < files.length && (
        <button type="button" className="link-btn" onClick={() => setAll(true)}>
          {plural("development.showAll", files.length)}
        </button>
      )}
      {unreported.length > 0 && (
        <div className="dev-note" role="note">
          <p>{t("development.unreported")}</p>
          <ul className="dev-paths mono">
            {unreported.map((p) => (
              <li key={p}>{p}</li>
            ))}
          </ul>
        </div>
      )}
    </>
  );
}

function FileDiff({ companyId, workspace, file }: { companyId: string; workspace: DevWorkspace; file: WorkspaceFile }) {
  const t = useT();
  const diff = useQuery({
    // Under the workspace's key: read again whenever its list of files is.
    queryKey: [...queryKeys.devWorkspace(companyId, workspace.id), "diff", file.path],
    queryFn: () => devWorkspacesApi.diff(companyId, workspace.id, file.path),
    refetchInterval: refreshEvery([workspace]),
    gcTime: 0,
  });
  if (diff.isPending) return <Skeleton lines={3} />;
  if (diff.error) return <LoadProblem compact error={diff.error} title={t("development.diffFailed")} onRetry={() => void diff.refetch()} />;
  const d = diff.data;
  if (d.state === "unreadable")
    return (
      <p className="muted dev-diff-note selectable">
        {t("development.diffFailed")}: <BackendReason text={d.reason} />
      </p>
    );
  if (d.state !== "patch" && d.state !== "new_file") return <p className="muted dev-diff-note">{t(`development.diff.${d.state}`)}</p>;
  const lines = diffLines(d.text, d.state === "new_file");
  if (lines.length === 0) return <p className="muted dev-diff-note">{t("development.diff.empty")}</p>;
  // Plain text only: the content is an employee's, so it is never rendered as markup.
  return (
    <>
      <pre className="dev-diff mono selectable" tabIndex={0} role="region" aria-label={t("development.diffOf", { file: file.path })}>
        {lines.map((l, i) => (
          <span key={i} className={`dev-line dev-line-${l.kind}`}>
            {l.text}
            {"\n"}
          </span>
        ))}
      </pre>
      {d.truncated && <p className="muted dev-diff-note">{t("development.diffCut")}</p>}
    </>
  );
}

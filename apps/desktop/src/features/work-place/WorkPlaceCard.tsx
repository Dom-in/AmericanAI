/** On a task: where an outside agent works, the owner's choice when it is not clear, and the folder with the results. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, FolderOpen } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Button, Field, Panel } from "@/components/ui";
import { HelperAppCard } from "@/features/helper-apps/HelperAppCard";
import { GuideLink } from "@/features/pull-request-guide/GuideLink";
import { suggestClonePath, validateClonePath } from "@/features/repositories/logic";
import { api, type TaskCategory } from "@/lib/api";
import { workPlaceApi, type PlaceChoice, type PlaceRepo, type TaskFolder, type TaskWorkPlace } from "@/lib/api-work-place";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Where downloaded repositories go unless the owner says otherwise. */
const CLONE_BASE = "C:\\Code";

/** Work that is never about code. */
const NO_CODE: readonly TaskCategory[] = ["research", "documentation"];

/** `stamp` changes whenever the task does, so the card follows it. */
export const useWorkPlace = (taskId: string, stamp: string) => useQuery({ queryKey: ["work-place", taskId, stamp], queryFn: () => workPlaceApi.get(taskId), placeholderData: (before) => before });

export function WorkPlaceCard({ taskId, category, place }: { taskId: string; category: TaskCategory; place: TaskWorkPlace | undefined }) {
  const t = useT();
  const client = useQueryClient();
  const act = useMutation({
    mutationFn: async (a: { start: true } | { start?: never; choice: PlaceChoice; downloadTo?: string }) => {
      if (a.start) return void (await api.workStart(taskId));
      if (a.downloadTo && a.choice.kind === "repository") await workPlaceApi.download(a.choice.repository_id, a.downloadTo);
      // A finished download starts the task by itself when it was the only one missing.
      if (!a.downloadTo || (await workPlaceApi.get(taskId)).choose) await workPlaceApi.choose(taskId, a.choice);
    },
    onSettled: () => Promise.all([client.invalidateQueries({ queryKey: queryKeys.tasks }), client.invalidateQueries({ queryKey: ["work-place", taskId] })]),
    onError: (e) => toast("error", t("tasks.place.failed"), e instanceof Error ? e.message : String(e)),
  });
  const open = () => workPlaceApi.openFolder(taskId).catch((e: unknown) => toast("error", t("tasks.place.openFailed"), e instanceof Error ? e.message : String(e)));
  if (!place) return null;
  if (place.git_missing) {
    return (
      <Panel title={t("runStatus.line.git_missing")}>
        <HelperAppCard appId="git" onReady={() => act.mutate({ start: true })} />
      </Panel>
    );
  }
  if (place.choose) return <PlaceQuestion repositories={place.repositories} busy={act.isPending} onChoose={(choice, downloadTo) => act.mutate(downloadTo ? { choice, downloadTo } : { choice })} />;
  if (!place.folder) return null;
  return (
    <>
      <FolderCard folder={place.folder} onOpen={() => void open()} />
      {!NO_CODE.includes(category) && <GuideLink intro={t("prGuide.offerTask")} />}
    </>
  );
}

export function PlaceQuestion({ repositories, busy, onChoose }: { repositories: readonly PlaceRepo[]; busy: boolean; onChoose: (choice: PlaceChoice, downloadTo?: string) => void }) {
  const t = useT();
  const [downloading, setDownloading] = useState<PlaceRepo | null>(null);
  const [path, setPath] = useState("");
  const pathError = path ? validateClonePath(path) : null;
  const unsettled = repositories.length === 0;
  const pick = (r: PlaceRepo) => {
    if (r.downloaded) return onChoose({ kind: "repository", repository_id: r.repository_id });
    setDownloading(r);
    setPath(suggestClonePath(CLONE_BASE, r.name.split("/").pop() ?? r.name));
  };
  return (
    <Panel title={t(unsettled ? "repositories.company.question" : "tasks.place.question")}>
      <div className="stack">
        <p>{t(unsettled ? "tasks.place.unsettled" : "tasks.place.body")}</p>
        {downloading ? (
          <>
            <Field label={t("repositories.connect.cloneInto")} error={pathError}>
              {(p) => <input {...p} className="input mono" value={path} spellCheck={false} onChange={(e) => setPath(e.currentTarget.value)} />}
            </Field>
            <div className="task-head-actions">
              <Button variant="ghost" disabled={busy} onClick={() => setDownloading(null)}>
                {t("common.cancel")}
              </Button>
              <Button variant="primary" icon={Download} busy={busy} disabled={!path || Boolean(pathError)} onClick={() => onChoose({ kind: "repository", repository_id: downloading.repository_id }, path)}>
                {t("tasks.place.download", { name: downloading.name })}
              </Button>
            </div>
          </>
        ) : (
          <div className="task-head-actions">
            {unsettled && (
              <Link to="/repositories" className="btn btn-primary">
                <span>{t("runStatus.link.repositoryCompany")}</span>
              </Link>
            )}
            {repositories.map((r) => (
              <Button key={r.repository_id} disabled={busy} onClick={() => pick(r)}>
                {r.downloaded ? r.name : t("tasks.place.download", { name: r.name })}
              </Button>
            ))}
            <Button disabled={busy} onClick={() => onChoose({ kind: "own_folder" })}>
              {t("tasks.place.without")}
            </Button>
          </div>
        )}
      </div>
    </Panel>
  );
}

const PathList = ({ paths }: { paths: readonly string[] }) => (
  <ul className="selectable">
    {paths.map((p) => (
      <li key={p} className="mono">
        {p}
      </li>
    ))}
  </ul>
);

export function FolderCard({ folder, onOpen }: { folder: TaskFolder; onOpen: () => void }) {
  const t = useT();
  const { state } = folder;
  return (
    <Panel
      title={t("tasks.place.files")}
      actions={
        <Button size="sm" icon={FolderOpen} onClick={onOpen}>
          {t("tasks.place.open")}
        </Button>
      }
    >
      <p className={state.kind === "apart" ? "tone-warn" : undefined}>{t(`tasks.place.state.${state.kind}`)}</p>
      {state.kind === "apart" && <PathList paths={state.files} />}
      {folder.left_out.length > 0 && (
        <>
          <p className="tone-warn">{t("tasks.place.leftOut")}</p>
          <PathList paths={folder.left_out} />
        </>
      )}
    </Panel>
  );
}

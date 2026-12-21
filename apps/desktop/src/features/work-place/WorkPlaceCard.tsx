/** On a task: where an outside agent works, the owner's choice when it is not clear, and the folder with the results. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Download, FolderOpen } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Button, Panel } from "@/components/ui";
import { HelperAppCard } from "@/features/helper-apps/HelperAppCard";
import { GuideLink } from "@/features/pull-request-guide/GuideLink";
import { CloneFolder } from "@/features/repositories/CloneFolder";
import { validateClonePath } from "@/features/repositories/logic";
import { api, type TaskCategory } from "@/lib/api";
import { repositoriesApi } from "@/lib/api-repositories";
import { appName } from "@/features/external-agents/logic";
import { extAgentsApi } from "@/lib/api-ext-agents";
import { workPlaceApi, type PlaceChoice, type PlaceRepo, type TaskFolder, type TaskWorkPlace, type TrustAsk } from "@/lib/api-work-place";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Work that is never about code. */
const NO_CODE: readonly TaskCategory[] = ["research", "documentation"];

/** `stamp` changes whenever the task does, so the card follows it. */
export const useWorkPlace = (taskId: string, stamp: string) => useQuery({ queryKey: ["work-place", taskId, stamp], queryFn: () => workPlaceApi.get(taskId), placeholderData: (before) => before });

export function WorkPlaceCard({ taskId, category, place }: { taskId: string; category: TaskCategory; place: TaskWorkPlace | undefined }) {
  const t = useT();
  const client = useQueryClient();
  const act = useMutation({
    mutationFn: async (a: { start: true } | { trust: TrustAsk } | { open: string } | { choice: PlaceChoice; downloadTo?: string }) => {
      if ("start" in a) return void (await api.workStart(taskId));
      // The app starts the held tasks by itself once it is trusted.
      if ("trust" in a) return void (await extAgentsApi.setRepoTrusted(a.trust.company_id, a.trust.repository_id, true));
      if ("open" in a) {
        await repositoriesApi.setSettings(a.open, { selected_for_agents: true });
        // The app starts the task by itself when this was all it waited for.
        const now = await workPlaceApi.get(taskId);
        if (now.choose && now.repositories.some((r) => r.repository_id === a.open && r.downloaded)) await workPlaceApi.choose(taskId, { kind: "repository", repository_id: a.open });
        return;
      }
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
  if (place.trust) return <TrustQuestion ask={place.trust} busy={act.isPending} onTrust={() => act.mutate({ trust: place.trust as TrustAsk })} />;
  if (place.choose) return <PlaceQuestion repositories={place.repositories} busy={act.isPending} onChoose={(choice, downloadTo) => act.mutate(downloadTo ? { choice, downloadTo } : { choice })} onOpen={(open) => act.mutate({ open })} />;
  if (!place.folder) return null;
  return (
    <>
      <FolderCard folder={place.folder} onOpen={() => void open()} />
      {!NO_CODE.includes(category) && <GuideLink intro={t("prGuide.offerTask")} />}
    </>
  );
}

export function PlaceQuestion({ repositories, busy, onChoose, onOpen }: { repositories: readonly PlaceRepo[]; busy: boolean; onChoose: (choice: PlaceChoice, downloadTo?: string) => void; onOpen: (repositoryId: string) => void }) {
  const t = useT();
  const [downloading, setDownloading] = useState<PlaceRepo | null>(null);
  const [path, setPath] = useState("");
  const pathError = path ? validateClonePath(path) : null;
  const unsettled = repositories.length === 0;
  const closed = repositories.filter((r) => r.closed);
  const pick = (r: PlaceRepo) => {
    if (r.downloaded) return onChoose({ kind: "repository", repository_id: r.repository_id });
    setDownloading(r);
    setPath("");
  };
  return (
    <Panel title={t(unsettled ? "repositories.company.question" : "tasks.place.question")}>
      <div className="stack">
        {(unsettled || closed.length < repositories.length) && <p>{t(unsettled ? "tasks.place.unsettled" : "tasks.place.body")}</p>}
        {!downloading &&
          closed.map((r) => (
            <div key={r.repository_id} className="stack">
              <p>{t("prGuide.why.closed_to_employees", { name: r.name })}</p>
              <div className="task-head-actions">
                <Button variant="primary" disabled={busy} onClick={() => onOpen(r.repository_id)}>
                  {t("prGuide.do.letWork")}
                </Button>
              </div>
            </div>
          ))}
        {downloading ? (
          <>
            <CloneFolder value={path} name={downloading.name.split("/").pop() ?? downloading.name} onChange={setPath} />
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
            {repositories.filter((r) => !r.closed).map((r) => (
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

/** The AI app loads settings from the repository: the owner says whether they trust it. */
export function TrustQuestion({ ask, busy, onTrust }: { ask: TrustAsk; busy: boolean; onTrust: () => void }) {
  const t = useT();
  const words = { app: appName(ask.app), repo: ask.repository };
  return (
    <Panel title={t("prGuide.blocker.repository_not_trusted", words)}>
      <div className="stack">
        <p>{t("prGuide.gives.repository_not_trusted", words)}</p>
        <div className="task-head-actions">
          <Button variant="primary" busy={busy} onClick={onTrust}>
            {t("prGuide.unblock.repository_not_trusted", words)}
          </Button>
        </div>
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

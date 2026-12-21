/**
 * Cleaning up a workspace: the folder is deleted, the branch and its commits stay. Everything
 * that is in no commit is listed first, and the exact list goes back with the request: if the
 * folder holds anything else by then, nothing is deleted.
 */
import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { BackendReason } from "@/components/BackendReason";
import { Dialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Skeleton } from "@/components/ui";
import { devWorkspacesApi, type DevWorkspace, type UnsavedItem } from "@/lib/api-dev-workspaces";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { mayCleanUp, splitUnsaved } from "./logic";

export function CleanUpDialog({ companyId, workspace: w, onClose, onDone }: { companyId: string; workspace: DevWorkspace; onClose: () => void; onDone: () => void }) {
  const t = useT();
  const [agreed, setAgreed] = useState(false);
  const preview = useQuery({
    // Not under the workspace's own key: a list being confirmed must not change by itself.
    queryKey: [...queryKeys.devWorkspaceCleanup(companyId, w.id)],
    queryFn: () => devWorkspacesApi.cleanupPreview(companyId, w.id),
    gcTime: 0,
    staleTime: 0,
    refetchOnWindowFocus: false,
  });
  const clean = useMutation({
    mutationFn: (seen: readonly UnsavedItem[]) => devWorkspacesApi.cleanUp(companyId, w.id, seen.map(({ path, sha256 }) => ({ path, sha256 }))),
    onSuccess: () => {
      toast("success", t(w.missing ? "development.takenOff" : "development.cleaned"), t("development.branchStays", { branch: w.branch }));
      onDone();
    },
    onError: (e) => {
      toast("error", t("development.notCleaned"), failText(e));
      // What is there now must be looked at, and agreed to, again.
      setAgreed(false);
      void preview.refetch();
    },
  });
  const p = preview.isFetching ? undefined : preview.data;
  const { work, ignored } = splitUnsaved(p?.unsaved ?? []);

  return (
    <Dialog
      open
      onClose={onClose}
      title={t(w.missing ? "development.takeOffTitle" : "development.cleanUpTitle")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} data-autofocus>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" disabled={!mayCleanUp(p, agreed)} busy={clean.isPending} onClick={() => p && clean.mutate(p.unsaved)}>
            {t(w.missing ? "development.takeOffList" : work.length > 0 ? "development.deleteWithWork" : "development.deleteFolder")}
          </Button>
        </>
      }
    >
      <div className="confirm-body">
        {preview.error ? (
          <LoadProblem compact error={preview.error} title={t("development.previewFailed")} onRetry={() => void preview.refetch()} />
        ) : !p ? (
          <>
            <p className="muted">{t("development.checking")}</p>
            <Skeleton lines={3} />
          </>
        ) : p.blocked ? (
          <p role="alert">
            {t("development.cannotCleanUp")} <BackendReason text={p.blocked} />
          </p>
        ) : (
          <>
            <p>{t(w.missing ? "development.takeOffBody" : "development.cleanUpBody", { branch: p.branch })}</p>
            {!w.missing && p.unsaved.length === 0 && <p>{t("development.nothingUnsaved")}</p>}
            {work.length > 0 && (
              <>
                <p className="dev-lost">
                  <strong>{t("development.lostWork")}</strong>
                </p>
                <Paths items={work} />
              </>
            )}
            {ignored.length > 0 && (
              <>
                <p>{t("development.lostIgnored")}</p>
                <Paths items={ignored} />
              </>
            )}
            {work.length > 0 && (
              <label className="dev-agree">
                <input type="checkbox" checked={agreed} onChange={(e) => setAgreed(e.currentTarget.checked)} />
                <span>{t("development.agree")}</span>
              </label>
            )}
          </>
        )}
      </div>
    </Dialog>
  );
}

function Paths({ items }: { items: readonly UnsavedItem[] }) {
  const t = useT();
  return (
    <ul className="dev-paths mono selectable" tabIndex={0}>
      {items.map((i) => (
        <li key={i.path}>
          {i.path} {i.sha256 === "deleted" && <span className="muted">{t("development.wasDeleted")}</span>}
        </li>
      ))}
    </ul>
  );
}

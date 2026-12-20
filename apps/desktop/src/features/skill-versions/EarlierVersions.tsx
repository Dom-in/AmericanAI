import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { History } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, ErrorState, Skeleton } from "@/components/ui";
import { skillVersionsApi, type ApprovedVersion } from "@/lib/api-skill-versions";
import { queryKeys } from "@/lib/events";
import { permissionItems } from "@/lib/extensions";
import { formatDate } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { restoreChanges } from "./logic";
import "./skill-versions.css";

interface Props {
  packageId: string;
  packageName: string;
}

/**
 * "Earlier versions": the versions of a skill package the owner approved,
 * with what each may do, and going back to one. Going back restores that
 * version's permissions too, so they are shown before it is confirmed.
 */
export function EarlierVersionsButton({ packageId, packageName }: Props) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button size="sm" icon={History} className="skill-versions-open" onClick={() => setOpen(true)}>
        {t("skillVersions.open")}
      </Button>
      {open && <EarlierVersionsDialog packageId={packageId} packageName={packageName} onClose={() => setOpen(false)} />}
    </>
  );
}

function EarlierVersionsDialog({ packageId, packageName, onClose }: Props & { onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const versions = useQuery({ queryKey: [...queryKeys.extensions, "versions", packageId], queryFn: () => skillVersionsApi.list(packageId) });
  const [target, setTarget] = useState<ApprovedVersion | null>(null);
  const restore = useMutation({
    mutationFn: (v: ApprovedVersion) => skillVersionsApi.restore(packageId, v),
    onSuccess: (_, v) => {
      toast("success", t("skillVersions.restored", { name: packageName, version: v.version }));
      onClose();
    },
    // A refused restore can also change what is kept, so reload either way.
    onSettled: () => void client.invalidateQueries({ queryKey: queryKeys.extensions }),
  });
  const choose = (v: ApprovedVersion | null) => {
    restore.reset();
    setTarget(v);
  };

  if (target) {
    return (
      <Dialog
        key="confirm"
        open
        onClose={onClose}
        title={t("skillVersions.confirmTitle", { version: target.version })}
        description={t("skillVersions.confirmBody", { name: packageName })}
        footer={
          <>
            <Button variant="ghost" onClick={() => choose(null)} disabled={restore.isPending} data-autofocus>
              {t("extensions.back")}
            </Button>
            <Button variant="primary" busy={restore.isPending} onClick={() => restore.mutate(target)}>
              {t("skillVersions.confirm", { version: target.version })}
            </Button>
          </>
        }
      >
        <Changes target={target} installed={versions.data?.find((v) => v.installed)} />
        {restore.error && <ErrorState compact error={restore.error} title={t("skillVersions.restoreFailed")} />}
      </Dialog>
    );
  }
  return (
    <Dialog key="list" open onClose={onClose} title={t("skillVersions.title", { name: packageName })} description={t("skillVersions.lede")} footer={<Button onClick={onClose}>{t("common.close")}</Button>}>
      {versions.error && <ErrorState compact error={versions.error} title={t("skillVersions.loadFailed")} onRetry={() => void versions.refetch()} />}
      {versions.isPending && <Skeleton lines={3} />}
      <ul className="skill-versions">
        {versions.data?.map((v) => (
          <VersionRow key={v.version} v={v} onChoose={() => choose(v)} />
        ))}
      </ul>
    </Dialog>
  );
}

function VersionRow({ v, onChoose }: { v: ApprovedVersion; onChoose: () => void }) {
  const t = useT();
  const may = permissionItems(v.granted).map((i) => i.label);
  return (
    <li>
      <div>
        <strong>{v.version}</strong> {v.installed && <Badge tone="ok">{t("skillVersions.inUse")}</Badge>}
        {v.approved_at && <p className="faint">{t("skillVersions.approvedOn", { date: formatDate(v.approved_at) })}</p>}
        <p className="muted selectable">{may.length === 0 ? t("skillVersions.mayNothing") : t("skillVersions.may", { items: may.join("; ") })}</p>
      </div>
      {v.restorable && (
        <Button size="sm" onClick={onChoose} aria-label={t("skillVersions.chooseLabel", { version: v.version })}>
          {t("skillVersions.choose")}
        </Button>
      )}
    </li>
  );
}

function Changes({ target, installed }: { target: ApprovedVersion; installed: ApprovedVersion | undefined }) {
  const t = useT();
  const c = restoreChanges(target, installed);
  return (
    <div className="skill-version-changes">
      {c.regained.length > 0 && <ChangeList warn title={t("skillVersions.regained")} items={c.regained} />}
      {c.lost.length > 0 && <ChangeList title={t("skillVersions.lost")} items={c.lost} />}
      {c.regained.length === 0 && c.lost.length === 0 && <p className="muted">{t("skillVersions.sameAccess")}</p>}
      {c.skillsBack.length > 0 && <ChangeList title={t("skillVersions.skillsBack")} items={c.skillsBack} />}
      {c.skillsGone.length > 0 && <ChangeList title={t("skillVersions.skillsGone")} items={c.skillsGone} />}
      <p className="faint">{t("skillVersions.kept")}</p>
    </div>
  );
}

function ChangeList({ title, items, warn }: { title: string; items: string[]; warn?: boolean }) {
  return (
    <section>
      <h3 className={warn ? "tone-warn" : undefined}>{title}</h3>
      <ul>
        {items.map((i) => (
          <li key={i} className="selectable">
            {i}
          </li>
        ))}
      </ul>
    </section>
  );
}

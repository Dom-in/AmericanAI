import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { LoadProblem, failText } from "@/components/LoadProblem";
import { Button, Metric, Panel, Skeleton } from "@/components/ui";
import { isNotConnected } from "@/lib/api";
import { RETENTION_CHOICES, RETENTION_KINDS, retentionDays, storageApi, withRetention, type RetentionKind, type StorageReport } from "@/lib/api-checkup";
import { folderName } from "@/lib/backups";
import { formatBytes, formatDateTime, formatInt } from "@/lib/format";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { blockerText, formatGrowth, worthCompacting } from "./storage";
import "./storage.css";

const STORAGE_KEY = ["checkup", "storage"] as const;

/** Storage health: sizes and growth from saved measurements, the largest tables, retention rules and compaction. Nothing is deleted or compacted without the owner's confirmation. */
export function StoragePanel() {
  const report = useQuery({ queryKey: STORAGE_KEY, queryFn: storageApi.report, retry: false });
  return (
    <Panel title={t("checkup.storage.title")} actions={<Button size="sm" busy={report.isFetching} onClick={() => void report.refetch()}>{t("checkup.storage.measure")}</Button>}>
      {report.error ? (
        isNotConnected(report.error) ? (
          <p className="muted">{t("checkup.storage.needsApp")}</p>
        ) : (
          <LoadProblem error={report.error} title={t("checkup.storage.failed")} onRetry={() => void report.refetch()} />
        )
      ) : report.isPending ? (
        <Skeleton lines={4} />
      ) : (
        <StorageBody report={report.data} onChanged={() => void report.refetch()} />
      )}
    </Panel>
  );
}

function StorageBody({ report: r, onChanged }: { report: StorageReport; onChanged: () => void }) {
  const growth = r.growth;
  return (
    <div className="stack">
      <div className="metric-strip" role="status">
        <Metric label={t("checkup.storage.dbSize")} value={r.database ? formatBytes(r.database.bytes) : "—"} note={r.database ? t("checkup.storage.freeInside", { size: formatBytes(r.database.free_bytes) }) : undefined} />
        <Metric label={t("checkup.storage.folderSize")} value={r.data_folder ? formatBytes(r.data_folder.total.bytes) : "—"} note={r.data_folder?.total.truncated ? t("checkup.storage.atLeast") : undefined} />
        <Metric label={t("checkup.storage.dbGrowth")} value={growth ? formatGrowth(growth.db_bytes_per_day) : t("checkup.storage.notEnoughData")} />
        <Metric label={t("checkup.storage.folderGrowth")} value={growth?.data_bytes_per_day != null ? formatGrowth(growth.data_bytes_per_day) : t("checkup.storage.notEnoughData")} />
      </div>
      <p className="faint">
        {growth
          ? t("checkup.storage.growthBasis", { count: growth.samples, from: formatDateTime(growth.from), to: formatDateTime(growth.to) })
          : t("checkup.storage.growthPending", { count: r.samples.length })}
      </p>
      {r.database_error && <p className="faint selectable">{t("checkup.storage.dbUnreadable", { reason: r.database_error })}</p>}
      {!r.data_folder && <p className="faint">{t("checkup.storage.noFolder")}</p>}

      {r.data_folder && (
        <section className="stack">
          <h3>{t("checkup.storage.folderParts")}</h3>
          <p className="faint selectable mono">{r.data_folder.path}</p>
          <div className="table-wrap">
            <table className="table storage-table" aria-label={t("checkup.storage.folderParts")}>
              <thead>
                <tr>
                  <th scope="col">{t("checkup.storage.col.part")}</th>
                  <th scope="col" className="num">
                    {t("checkup.storage.col.bytes")}
                  </th>
                  <th scope="col" className="num">
                    {t("checkup.storage.col.files")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {r.data_folder.parts.map((p) => (
                  <tr key={p.name}>
                    <td>{p.name === "database" ? t("checkup.storage.partDatabase") : p.name === "other files" ? t("checkup.storage.partOther") : folderName(p.name)}</td>
                    <td className="num">{formatBytes(p.size.bytes)}</td>
                    <td className="num">{formatInt(p.size.files)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          {r.data_folder.total.unreadable > 0 && <p className="faint">{t("checkup.storage.unreadable", { count: r.data_folder.total.unreadable })}</p>}
        </section>
      )}

      {r.database && r.database.largest_tables.length > 0 && (
        <section className="stack">
          <h3>{t("checkup.storage.largestTables")}</h3>
          <div className="table-wrap">
            <table className="table storage-table" aria-label={t("checkup.storage.largestTables")}>
              <thead>
                <tr>
                  <th scope="col">{t("checkup.storage.col.table")}</th>
                  <th scope="col" className="num">
                    {t("checkup.storage.col.size")}
                  </th>
                  <th scope="col" className="num">
                    {t("checkup.storage.col.rows")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {r.database.largest_tables.map((tb) => (
                  <tr key={tb.table}>
                    <td className="mono">{tb.table}</td>
                    <td className="num">{formatBytes(tb.bytes)}</td>
                    <td className="num">{formatInt(tb.rows)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

      <Retention report={r} onChanged={onChanged} />
      <Compact report={r} onChanged={onChanged} />
    </div>
  );
}

function Retention({ report: r, onChanged }: { report: StorageReport; onChanged: () => void }) {
  const [deleting, setDeleting] = useState<RetentionKind | null>(null);
  const save = useMutation({
    mutationFn: storageApi.setRetention,
    onSuccess: () => {
      toast("success", t("checkup.storage.retentionSaved"));
      onChanged();
    },
    onError: (e) => toast("error", t("checkup.storage.retentionSaveFailed"), failText(e)),
  });
  const apply = useMutation({
    mutationFn: storageApi.applyRetention,
    onSuccess: (removed) => {
      setDeleting(null);
      toast("success", t("checkup.storage.deleted"), t("checkup.storage.deletedBody", { rows: formatInt(removed.rows), runs: formatInt(removed.runs) }));
      onChanged();
    },
    onError: (e) => toast("error", t("checkup.storage.deleteFailed"), failText(e)),
  });
  const pending = deleting ? r.retention_previews.find((p) => p.kind === deleting)?.would_remove : null;
  return (
    <section className="stack">
      <h3>{t("checkup.storage.retention")}</h3>
      <p className="faint">{t("checkup.storage.retentionIntro")}</p>
      {r.retention_error && <p className="faint selectable">{t("checkup.storage.retentionUnreadable", { reason: r.retention_error })}</p>}
      <div className="table-wrap">
        <table className="table storage-table" aria-label={t("checkup.storage.retention")}>
          <thead>
            <tr>
              <th scope="col">{t("checkup.storage.col.records")}</th>
              <th scope="col">{t("checkup.storage.col.keep")}</th>
              <th scope="col">{t("checkup.storage.col.deletingNow")}</th>
              <th scope="col" aria-label={t("checkup.storage.col.actions")} />
            </tr>
          </thead>
          <tbody>
            {RETENTION_KINDS.map((kind) => {
              const days = retentionDays(r.retention, kind);
              const preview = r.retention_previews.find((p) => p.kind === kind)?.would_remove ?? null;
              const id = `retention-${kind}`;
              return (
                <tr key={kind}>
                  <td>
                    <div className="cell-stack">
                      <label htmlFor={id}>
                        <strong>{t(`checkup.storage.kind.${kind}`)}</strong>
                      </label>
                      <span className="faint">{t(`checkup.storage.kindHint.${kind}`)}</span>
                    </div>
                  </td>
                  <td>
                    <select
                      id={id}
                      className="select storage-keep"
                      value={days == null ? "" : String(days)}
                      disabled={save.isPending}
                      onChange={(e) => save.mutate(withRetention(r.retention, kind, e.target.value === "" ? null : Number(e.target.value)))}
                    >
                      <option value="">{t("checkup.storage.keepForever")}</option>
                      {RETENTION_CHOICES.map((d) => (
                        <option key={d} value={d}>
                          {t("checkup.storage.keepDays", { count: d })}
                        </option>
                      ))}
                    </select>
                  </td>
                  <td className="faint">{!preview ? t("checkup.storage.keptAll") : preview.rows === 0 ? t("checkup.storage.nothingOld") : t("checkup.storage.deletedBody", { rows: formatInt(preview.rows), runs: formatInt(preview.runs) })}</td>
                  <td className="storage-action">
                    {preview && preview.rows > 0 && (
                      <Button size="sm" variant="danger-quiet" onClick={() => setDeleting(kind)}>
                        {t("checkup.storage.deleteNow")}
                      </Button>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      <p className="faint">
        {t("checkup.storage.auditNever")} <Link to="/audit">{t("checkup.storage.auditLink")}</Link>
      </p>
      <ConfirmDialog
        open={!!deleting}
        onClose={() => setDeleting(null)}
        onConfirm={() => deleting && apply.mutate(deleting)}
        title={t("checkup.storage.deleteTitle")}
        confirmLabel={t("checkup.storage.deleteNow")}
        danger
        busy={apply.isPending}
      >
        {deleting && pending && <p>{t("checkup.storage.deleteBody", { what: t(`checkup.storage.kind.${deleting}`), rows: formatInt(pending.rows), runs: formatInt(pending.runs) })}</p>}
      </ConfirmDialog>
    </section>
  );
}

function Compact({ report: r, onChanged }: { report: StorageReport; onChanged: () => void }) {
  const [asking, setAsking] = useState(false);
  const compact = useMutation({
    mutationFn: storageApi.compact,
    onSuccess: (out) => {
      setAsking(false);
      toast("success", t("checkup.storage.compacted"), t("checkup.storage.compactedBody", { before: formatBytes(out.bytes_before), after: formatBytes(out.bytes_after) }));
      onChanged();
    },
    onError: (e) => {
      setAsking(false);
      toast("error", t("checkup.storage.compactFailed"), failText(e));
      onChanged();
    },
  });
  const blocked = r.compact_blockers.length > 0;
  return (
    <section className="stack">
      <h3>{t("checkup.storage.compact")}</h3>
      <p className="faint">{worthCompacting(r) ? t("checkup.storage.compactWorth", { size: formatBytes(r.database?.free_bytes ?? 0) }) : t("checkup.storage.compactIntro")}</p>
      {blocked && (
        <ul className="plain-list" aria-label={t("checkup.storage.compactWaits")}>
          {r.compact_blockers.map((b) => (
            <li key={b.kind} className="faint">
              {blockerText(b)}
            </li>
          ))}
        </ul>
      )}
      <div>
        <Button size="sm" why={blocked && t("whyOff.above")} disabled={!r.database} onClick={() => setAsking(true)}>
          {t("checkup.storage.compactNow")}
        </Button>
      </div>
      <ConfirmDialog open={asking} onClose={() => setAsking(false)} onConfirm={() => compact.mutate()} title={t("checkup.storage.compactTitle")} confirmLabel={t("checkup.storage.compactNow")} busy={compact.isPending}>
        <p>{t("checkup.storage.compactBody")}</p>
      </ConfirmDialog>
    </section>
  );
}

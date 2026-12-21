import { useMutation } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { failText } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { backupsApi, type BackupEntry, type ExportedBackup } from "@/lib/api-backups";
import { folderPathProblem } from "@/lib/backups";
import { formatBytes } from "@/lib/format";
import { t } from "@/lib/i18n";

/**
 * Copy a backup to a folder the owner names. This build has no folder picker
 * (no dialog plugin is installed), so the folder is typed; it must exist and
 * be outside the data folder.
 */
export function ExportDialog({ backup, onClose }: { backup: BackupEntry | null; onClose: () => void }) {
  const [folder, setFolder] = useState("");
  const [tried, setTried] = useState(false);
  const [done, setDone] = useState<ExportedBackup | null>(null);
  const copy = useMutation({
    mutationFn: (args: { path: string; destination: string }) => backupsApi.exportTo(args.path, args.destination),
    onSuccess: setDone,
  });
  const problem = folderPathProblem(folder);
  const close = () => {
    if (copy.isPending) return;
    setFolder("");
    setTried(false);
    setDone(null);
    copy.reset();
    onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    if (!problem && backup) copy.mutate({ path: backup.path, destination: folder.trim() });
  };

  return (
    <Dialog
      open={backup !== null}
      onClose={close}
      title={done ? t("backups.copied") : t("backups.copyToAnother")}
      description={done ? undefined : t("backups.copyToAnotherDesc")}
      footer={
        done ? (
          <Button variant="primary" onClick={close}>
            {t("backups.done")}
          </Button>
        ) : (
          <>
            <Button variant="ghost" onClick={close}>
              {t("common.cancel")}
            </Button>
            <Button variant="primary" type="submit" form="export-backup" busy={copy.isPending}>
              {t("backups.copy")}
            </Button>
          </>
        )
      }
    >
      {done ? (
        <div className="stack">
          <p>{t("backups.copiedBody", { size: formatBytes(done.size_bytes) })}</p>
          <p className="mono selectable">{done.path}</p>
        </div>
      ) : (
        <form id="export-backup" className="form" onSubmit={submit} noValidate>
          {backup && <p className="mono selectable">{backup.file_name}</p>}
          <Field
            label={t("backups.destination")}
            error={(tried ? problem : null) ?? (copy.error ? failText(copy.error) : null)}
            hint={t("backups.destinationHint")}
          >
            {(p) => <input className="input mono" placeholder="D:\Backups\AmericanAI" spellCheck={false} value={folder} onChange={(e) => setFolder(e.target.value)} {...p} />}
          </Field>
        </form>
      )}
    </Dialog>
  );
}

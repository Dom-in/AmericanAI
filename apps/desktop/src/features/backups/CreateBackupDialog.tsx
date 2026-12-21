import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Lock } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { BackendReason } from "@/components/BackendReason";
import { failText } from "@/components/LoadProblem";
import { Button, Field } from "@/components/ui";
import { backupsApi, type BackupReport } from "@/lib/api-backups";
import { passphraseProblem } from "@/lib/backups";
import { queryKeys } from "@/lib/events";
import { formatBytes } from "@/lib/format";
import { toast } from "@/lib/toast";
import { t, plural as tp } from "@/lib/i18n";

/** Back up now: what is included, optional encryption, then the result and its warnings. */
export function CreateBackupDialog({ open, onClose, minPassphraseChars }: { open: boolean; onClose: () => void; minPassphraseChars: number }) {
  const client = useQueryClient();
  const [encrypt, setEncrypt] = useState(false);
  const [passphrase, setPassphrase] = useState("");
  const [repeat, setRepeat] = useState("");
  const [tried, setTried] = useState(false);
  const [result, setResult] = useState<BackupReport | null>(null);

  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.backups });
  const create = useMutation({
    mutationFn: () => backupsApi.create(encrypt ? passphrase : null),
    onSuccess: (report) => {
      setResult(report);
      setPassphrase("");
      setRepeat("");
      refresh();
    },
    onError: (e) => {
      refresh();
      toast("error", t("backups.notMade"), failText(e));
    },
  });
  const cancel = useMutation({
    mutationFn: backupsApi.cancel,
    onError: (e) => toast("error", t("backups.cancelBackupFailed"), failText(e)),
  });

  const problem = encrypt ? (passphrase === "" ? t("backups.enterPassphrase") : passphraseProblem(passphrase, repeat, minPassphraseChars)) : null;
  /** "The two entries differ" belongs to the second field, everything else to the first. */
  const differs = problem === t("backups.entriesDiffer");
  const close = () => {
    if (create.isPending) return;
    setResult(null);
    setTried(false);
    setEncrypt(false);
    setPassphrase("");
    setRepeat("");
    onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    if (!problem) create.mutate();
  };

  if (result) {
    return (
      <Dialog open={open} onClose={close} title={t("backups.made")} footer={<Button variant="primary" onClick={close}>{t("backups.done")}</Button>}>
        <div className="stack">
          <p>
            {t(result.verified ? "backups.madeVerified" : "backups.madeUnverified", { size: formatBytes(result.size_bytes) })}{" "}
            {t(result.encrypted ? "backups.containsEncrypted" : "backups.contains", { files: tp("backups.nWorkspaceFiles", result.file_count), size: formatBytes(result.content_bytes) })}
          </p>
          <p className="mono selectable">{result.path}</p>
          {result.encrypted && <p className="note note-warn">{t("backups.keepPassphrase")}</p>}
          {result.warnings.length > 0 && (
            <ul className="plain-list selectable">
              {result.warnings.map((w) => (
                <li key={w}>
                  <BackendReason text={w} />
                </li>
              ))}
            </ul>
          )}
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog
      open={open}
      onClose={close}
      title={t("backups.backUpNow")}
      description={t("backupsSimple.createDesc")}
      footer={
        <>
          {create.isPending ? (
            <Button variant="ghost" onClick={() => cancel.mutate()} busy={cancel.isPending}>
              {t("backups.cancelBackup")}
            </Button>
          ) : (
            <Button variant="ghost" onClick={close}>
              {t("common.close")}
            </Button>
          )}
          <Button variant="primary" type="submit" form="create-backup" busy={create.isPending}>
            {create.isPending ? t("backups.backingUp") : t("backups.backUp")}
          </Button>
        </>
      }
    >
      <form id="create-backup" className="form" onSubmit={submit} noValidate>
        <ul className="plain-list">
          <li>{t("backups.included")}</li>
          <li>{t("backups.notIncluded")}</li>
          <li>{t("backups.keepsWorking")}</li>
        </ul>
        <label className="check-row">
          <input type="checkbox" checked={encrypt} disabled={create.isPending} onChange={(e) => setEncrypt(e.target.checked)} />
          <span>
            <Lock size={12} aria-hidden /> {t("backups.encryptWithPassphrase")}
          </span>
        </label>
        {encrypt && (
          <>
            <Field label={t("backups.passphrase")} error={tried && !differs ? problem : null} hint={t("backups.passphraseHint", { count: minPassphraseChars })}>
              {(p) => <input className="input" type="password" autoComplete="new-password" value={passphrase} disabled={create.isPending} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
            </Field>
            <Field label={t("backups.repeatPassphrase")} error={tried && differs ? problem : null}>
              {(p) => <input className="input" type="password" autoComplete="new-password" value={repeat} disabled={create.isPending} onChange={(e) => setRepeat(e.target.value)} {...p} />}
            </Field>
          </>
        )}
      </form>
    </Dialog>
  );
}

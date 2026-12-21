import { useMutation, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, RotateCcw } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { BackendReason } from "@/components/BackendReason";
import { failText } from "@/components/LoadProblem";
import { Button, ErrorState, Field } from "@/components/ui";
import { backupsApi, type RestorePlan, type StagedRestore } from "@/lib/api-backups";
import { backendText } from "@/lib/backendText";
import { BACKUP_KIND, RESTORE_CONFIRM_WORD, describeCompatibility, replacedLabel, restoreConfirmed, restoreConsequences } from "@/lib/backups";
import { sessionApi } from "@/lib/api-session";
import { queryKeys } from "@/lib/events";
import { needsReauthentication } from "@/lib/session";
import { formatDateTime, formatUntil } from "@/lib/format";
import { toast } from "@/lib/toast";
import { t, formatList } from "@/lib/i18n";

/** What to restore: a listed backup, or a file the owner named. */
export interface RestoreSource {
  path: string;
  /** `null` when not known (a file named by path). */
  encrypted: boolean | null;
}

/**
 * The three steps of a restore. 1: verify the backup and describe exactly
 * what it replaces. 2: the owner confirms by typing a word; a safety backup
 * is made and the restore is staged. 3: restart, which applies it before the
 * database opens.
 */
export function RestoreDialog({ source, onClose }: { source: RestoreSource | null; onClose: () => void }) {
  const client = useQueryClient();
  const [passphrase, setPassphrase] = useState("");
  const [typed, setTyped] = useState("");
  const [plan, setPlan] = useState<RestorePlan | null>(null);
  const [staged, setStaged] = useState<StagedRestore | null>(null);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.backups });

  const check = useMutation({
    mutationFn: (path: string) => backupsApi.plan(path, passphrase === "" ? null : passphrase),
    onSuccess: (p) => {
      stage.reset();
      setPlan(p);
    },
  });
  const stage = useMutation({
    mutationFn: (token: string) => backupsApi.stage(token, passphrase === "" ? null : passphrase, false),
    onSuccess: (s) => {
      setStaged(s);
      setPassphrase("");
      refresh();
    },
    onError: (e) => {
      // Asked to confirm identity: nothing was consumed, the plan stays.
      if (needsReauthentication(e.message)) return;
      // Otherwise the token is spent; the owner starts again from the check.
      setPlan(null);
      setTyped("");
      refresh();
    },
  });
  const [appPassphrase, setAppPassphrase] = useState("");
  const reauth = useMutation({
    mutationFn: () => sessionApi.reauthenticate(appPassphrase),
    onSuccess: () => {
      setAppPassphrase("");
      if (plan) stage.mutate(plan.confirmation_token);
    },
    onError: () => setAppPassphrase(""),
  });
  const restart = useMutation({
    mutationFn: backupsApi.restart,
    onError: (e) => toast("error", t("backups.restartFailed"), `${failText(e)} ${t("backups.restartYourself")}`),
  });

  const busy = check.isPending || stage.isPending || restart.isPending || reauth.isPending;
  const askIdentity = stage.error != null && needsReauthentication(stage.error.message);
  const close = () => {
    if (busy) return;
    setPassphrase("");
    setTyped("");
    setPlan(null);
    setStaged(null);
    setAppPassphrase("");
    check.reset();
    stage.reset();
    reauth.reset();
    onClose();
  };

  if (staged) {
    return (
      <Dialog
        open={source !== null}
        onClose={close}
        title={t("backups.restoreReady")}
        footer={
          <>
            <Button variant="ghost" onClick={close} disabled={restart.isPending}>
              {t("backups.restartLater")}
            </Button>
            <Button variant="primary" icon={RotateCcw} onClick={() => restart.mutate()} busy={restart.isPending}>
              {t("backups.restartNow")}
            </Button>
          </>
        }
      >
        <div className="stack">
          <p>
            {t("backups.nothingReplacedYet", { what: formatList(staged.will_replace.map(replacedLabel)) })}
          </p>
          {staged.safety_backup ? (
            <p>
              {t("backups.savedFirst")} <span className="mono selectable">{staged.safety_backup}</span>
            </p>
          ) : (
            <p className="note note-warn">{t("backups.noSafety")}</p>
          )}
          {staged.warnings.length > 0 && (
            <ul className="plain-list selectable">
              {staged.warnings.map((w) => (
                <li key={w}>
                  <BackendReason text={w} />
                </li>
              ))}
            </ul>
          )}
          <p className="muted">{t("backups.restartLaterHint")}</p>
        </div>
      </Dialog>
    );
  }

  if (plan) {
    // The folders a backup leaves out are already named among the consequences.
    const warnings = plan.warnings.filter((w) => backendText(w).key !== "backup.skipped");
    const confirmed = restoreConfirmed(typed);
    const submit = (e: FormEvent) => {
      e.preventDefault();
      if (confirmed) stage.mutate(plan.confirmation_token);
    };
    return (
      <Dialog
        open={source !== null}
        onClose={close}
        size="lg"
        title={t("backups.replaceTitle")}
        description={t("backups.replaceDesc", { date: formatDateTime(plan.backup_created_at), kind: BACKUP_KIND[plan.backup_kind].label.toLowerCase(), version: plan.backup_app_version })}
        footer={
          <>
            <Button variant="ghost" onClick={close} disabled={stage.isPending}>
              {t("backups.keepCurrent")}
            </Button>
            <Button variant="danger" type="submit" form="confirm-restore" why={!confirmed && t("whyOff.typeWord")} busy={stage.isPending}>
              {stage.isPending ? t("backups.preparing") : t("backups.replaceAndPrepare")}
            </Button>
          </>
        }
      >
        <form id="confirm-restore" className="form" onSubmit={submit} noValidate>
          <p className="note note-warn">
            <AlertTriangle size={13} aria-hidden />
            <span>{t("backups.replacesData")}</span>
          </p>
          <ul className="plain-list selectable">
            {restoreConsequences(plan).map((line) => (
              <li key={line}>{line}</li>
            ))}
            <li>{describeCompatibility(plan.compatibility)}</li>
          </ul>
          {warnings.length > 0 && (
            <ul className="plain-list selectable">
              {warnings.map((w) => (
                <li key={w}>
                  <BackendReason text={w} />
                </li>
              ))}
            </ul>
          )}
          {askIdentity ? (
            <Field label={t("backups.appPassphrase")} hint={t("backups.appPassphraseHint")} error={reauth.error ? failText(reauth.error) : null}>
              {(p) => (
                <div className="toolbar">
                  <input className="input" type="password" autoComplete="current-password" value={appPassphrase} onChange={(e) => setAppPassphrase(e.target.value)} {...p} />
                  <Button onClick={() => reauth.mutate()} busy={reauth.isPending} why={appPassphrase === "" && t("whyOff.missing")}>
                    {t("backups.confirmContinue")}
                  </Button>
                </div>
              )}
            </Field>
          ) : (
            stage.error && <ErrorState compact error={stage.error} title={t("backups.notPrepared")} />
          )}
          <Field label={t("backups.typeToConfirm", { word: RESTORE_CONFIRM_WORD })} hint={t("backups.confirmExpires", { when: formatUntil(plan.expires_at) })}>
            {(p) => <input className="input mono" autoComplete="off" spellCheck={false} value={typed} onChange={(e) => setTyped(e.target.value)} {...p} />}
          </Field>
        </form>
      </Dialog>
    );
  }

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (source) check.mutate(source.path);
  };
  return (
    <Dialog
      open={source !== null}
      onClose={close}
      title={t("backups.restoreTitle")}
      description={t("backups.restoreDesc")}
      footer={
        <>
          <Button variant="ghost" onClick={close} disabled={check.isPending}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="check-restore" busy={check.isPending}>
            {check.isPending ? t("backups.verifying") : t("backups.checkThis")}
          </Button>
        </>
      }
    >
      <form id="check-restore" className="form" onSubmit={submit} noValidate>
        {source && <p className="mono selectable">{source.path}</p>}
        {source?.encrypted !== false && (
          <Field label={t("backups.passphrase")} optional={source?.encrypted === null} hint={source?.encrypted ? t("backups.isEncrypted") : t("backups.onlyIfEncrypted")}>
            {(p) => <input className="input" type="password" autoComplete="off" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
          </Field>
        )}
        {check.error && <ErrorState compact error={check.error} title={t("backups.cannotRestore")} />}
        {stage.error && !check.error && <ErrorState compact error={stage.error} title={t("backups.notPreparedRetry")} />}
        {check.isPending && <p className="muted">{t("backups.reading")}</p>}
      </form>
    </Dialog>
  );
}

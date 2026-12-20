import { AlertTriangle } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import type { BackupEntry, RestorePlan } from "@/lib/api-backups";
import { RESTORE_CONFIRM_WORD, describeCompatibility, restoreConfirmed, restoreConsequences } from "@/lib/backups";
import { formatDateTime } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { recoveryApi } from "./api";

type Step = { at: "check" } | { at: "confirm"; plan: RestorePlan } | { at: "no_copy"; plan: RestorePlan; why: unknown };

/**
 * Restores a backup while the database cannot be opened. Same steps as the app's own restore:
 * check, confirm by typing a word, restart. If the damaged data cannot be copied first, going on
 * without that copy is asked for separately, on a newly checked plan.
 */
export function BringBackDialog({ backup, onClose }: { backup: BackupEntry; onClose: () => void }) {
  const t = useT();
  const [step, setStep] = useState<Step>({ at: "check" });
  const [passphrase, setPassphrase] = useState("");
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  const secret = passphrase === "" ? null : passphrase;

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    setError(null);
    try {
      await work();
    } catch (e) {
      setError(e);
    } finally {
      setBusy(false);
    }
  };

  const check = () => run(async () => setStep({ at: "confirm", plan: await recoveryApi.restorePlan(backup.path, secret) }));

  const replace = (plan: RestorePlan, withoutCopy: boolean) =>
    run(async () => {
      try {
        await recoveryApi.restoreStage(plan.confirmation_token, secret, withoutCopy);
      } catch (why) {
        // The token is spent either way, so any next attempt needs a fresh check.
        setTyped("");
        const fresh = await recoveryApi.restorePlan(backup.path, secret);
        setStep(withoutCopy ? { at: "confirm", plan: fresh } : { at: "no_copy", plan: fresh, why });
        if (withoutCopy) throw why;
        return;
      }
      await recoveryApi.start(false);
    });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (step.at === "check") void check();
    else if (restoreConfirmed(typed)) void replace(step.plan, step.at === "no_copy");
  };

  return (
    <Dialog
      open
      onClose={() => !busy && onClose()}
      title={t("recovery.bringBackTitle", { date: formatDateTime(backup.created_at) })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          {step.at === "check" ? (
            <Button variant="primary" type="submit" form="bring-back" busy={busy}>
              {t("recovery.checkBackup")}
            </Button>
          ) : (
            <Button variant="danger" type="submit" form="bring-back" busy={busy} disabled={!restoreConfirmed(typed)}>
              {t(step.at === "no_copy" ? "recovery.bringBackWithoutCopy" : "recovery.bringBackRestart")}
            </Button>
          )}
        </>
      }
    >
      <form id="bring-back" className="form" onSubmit={submit} noValidate>
        {step.at === "check" ? (
          <>
            <p>{t("recovery.checkBackupHint")}</p>
            {backup.encrypted && (
              <Field label={t("backups.passphrase")} hint={t("backups.isEncrypted")}>
                {(p) => <input className="input" type="password" autoComplete="off" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
              </Field>
            )}
          </>
        ) : (
          <>
            {step.at === "no_copy" && (
              <>
                <ErrorState compact error={step.why} title={t("recovery.noCopy")} />
                <p className="note note-warn">
                  <AlertTriangle size={13} aria-hidden />
                  <span>{t("recovery.noCopyHint")}</span>
                </p>
              </>
            )}
            <ul className="plain-list selectable">
              {restoreConsequences(step.plan)
                // The promise of a copy is not true in the step that goes on without one.
                .filter((line) => step.at !== "no_copy" || line !== t("backups.cons.safety"))
                .map((line) => (
                  <li key={line}>{line}</li>
                ))}
              <li>{describeCompatibility(step.plan.compatibility)}</li>
              {step.plan.warnings.map((w) => (
                <li key={w}>{w}</li>
              ))}
            </ul>
            <Field label={t("backups.typeToConfirm", { word: RESTORE_CONFIRM_WORD })}>
              {(p) => <input className="input mono" autoComplete="off" spellCheck={false} value={typed} onChange={(e) => setTyped(e.target.value)} {...p} />}
            </Field>
          </>
        )}
        {error != null && <ErrorState compact error={error} title={t("recovery.bringBackFailed")} />}
      </form>
    </Dialog>
  );
}

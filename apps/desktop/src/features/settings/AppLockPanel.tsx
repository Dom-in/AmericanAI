import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Lock, LockOpen } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field, Panel, Skeleton, Status } from "@/components/ui";
import { sessionApi } from "@/lib/api-session";
import { copyText } from "@/lib/clipboard";
import { queryKeys } from "@/lib/events";
import { useSessionState } from "@/lib/queries";
import { describeIdle, newPassphraseProblem } from "@/lib/session";
import { toast } from "@/lib/toast";
import { t } from "@/lib/i18n";

/** Set a passphrase (turns the app lock on), lock now, or turn the lock off. */
export function AppLockPanel() {
  const client = useQueryClient();
  const session = useSessionState();
  const [enabling, setEnabling] = useState(false);
  const [disabling, setDisabling] = useState(false);
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.session });
  const lock = useMutation({ mutationFn: sessionApi.lock, onSettled: refresh, onError: (e) => toast("error", t("settings.lockFailed"), e.message) });
  const s = session.data;

  return (
    <Panel title={t("settings.appLock")}>
      {session.error ? (
        <ErrorState compact error={session.error} title={t("settings.sessionReadFailed")} />
      ) : !s ? (
        <Skeleton lines={2} />
      ) : !s.available ? (
        <p className="muted">{t("settings.signInUnavailable")}</p>
      ) : s.mode === "locked" ? (
        <div className="stack">
          <div>
            <Status tone="ok">{t("settings.on")}</Status>
            <p className="muted">{t("settings.lockOnBody", { idle: describeIdle(s.idle_timeout_secs) })}</p>
          </div>
          <div className="toolbar">
            <Button icon={Lock} onClick={() => lock.mutate()} busy={lock.isPending}>
              {t("settings.lockNow")}
            </Button>
            <Button variant="ghost" icon={LockOpen} onClick={() => setDisabling(true)}>
              {t("settings.turnOffLock")}
            </Button>
          </div>
        </div>
      ) : (
        <div className="stack">
          <div>
            <Status tone="neutral">{t("settings.off")}</Status>
            <p className="muted">{t("settings.lockOffBody")}</p>
          </div>
          <div className="toolbar">
            <Button variant="primary" icon={Lock} onClick={() => setEnabling(true)}>
              {t("settings.setPassphrase")}
            </Button>
          </div>
        </div>
      )}
      <EnableDialog open={enabling} onClose={() => setEnabling(false)} onDone={refresh} />
      <DisableDialog open={disabling} onClose={() => setDisabling(false)} onDone={refresh} />
    </Panel>
  );
}

function EnableDialog({ open, onClose, onDone }: { open: boolean; onClose: () => void; onDone: () => void }) {
  const [passphrase, setPassphrase] = useState("");
  const [repeat, setRepeat] = useState("");
  const [tried, setTried] = useState(false);
  const [code, setCode] = useState<string | null>(null);
  const problem = newPassphraseProblem(passphrase, repeat);
  const enable = useMutation({
    mutationFn: () => sessionApi.enableLock(passphrase),
    onSuccess: (r) => {
      setPassphrase("");
      setRepeat("");
      setCode(r.recovery_code);
      onDone();
    },
  });
  const close = () => {
    if (enable.isPending) return;
    setPassphrase("");
    setRepeat("");
    setTried(false);
    setCode(null);
    enable.reset();
    onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    if (!problem) enable.mutate();
  };
  if (code) {
    return (
      <Dialog open={open} onClose={close} title={t("settings.saveRecoveryCode")} footer={<Button variant="primary" onClick={close}>{t("app.iHaveSavedIt")}</Button>}>
        <div className="stack">
          <p>{t("settings.recoveryCodeBody")}</p>
          <p className="mono selectable recovery-code">{code}</p>
          <div className="toolbar">
            <Button onClick={() => void copyText(code, t("app.recoveryCodeCopied"))}>{t("app.copy")}</Button>
          </div>
        </div>
      </Dialog>
    );
  }
  return (
    <Dialog
      open={open}
      onClose={close}
      title={t("settings.setPassphrase")}
      description={t("settings.setPassphraseDesc")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="enable-lock" busy={enable.isPending}>
            {t("settings.turnOnLock")}
          </Button>
        </>
      }
    >
      <form id="enable-lock" className="form" onSubmit={submit} noValidate>
        <Field label={t("app.passphrase")} hint={t("settings.atLeast8")}>
          {(p) => <input className="input" type="password" autoComplete="new-password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
        </Field>
        <Field label={t("settings.repeatPassphrase")} error={tried ? problem : (enable.error?.message ?? null)}>
          {(p) => <input className="input" type="password" autoComplete="new-password" value={repeat} onChange={(e) => setRepeat(e.target.value)} {...p} />}
        </Field>
      </form>
    </Dialog>
  );
}

function DisableDialog({ open, onClose, onDone }: { open: boolean; onClose: () => void; onDone: () => void }) {
  const [passphrase, setPassphrase] = useState("");
  const disable = useMutation({
    mutationFn: () => sessionApi.disableLock(passphrase),
    onSuccess: () => {
      setPassphrase("");
      toast("success", t("settings.lockTurnedOff"));
      onDone();
      onClose();
    },
    onError: () => setPassphrase(""),
  });
  const close = () => {
    if (disable.isPending) return;
    setPassphrase("");
    disable.reset();
    onClose();
  };
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (passphrase !== "") disable.mutate();
  };
  return (
    <Dialog
      open={open}
      onClose={close}
      title={t("settings.turnOffLockTitle")}
      description={t("settings.turnOffLockDesc")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("settings.keepOn")}
          </Button>
          <Button variant="danger" type="submit" form="disable-lock" busy={disable.isPending} disabled={passphrase === ""}>
            {t("settings.turnOff")}
          </Button>
        </>
      }
    >
      <form id="disable-lock" className="form" onSubmit={submit} noValidate>
        <Field label={t("settings.currentPassphrase")} error={disable.error?.message ?? null}>
          {(p) => <input className="input" type="password" autoComplete="current-password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
        </Field>
      </form>
    </Dialog>
  );
}

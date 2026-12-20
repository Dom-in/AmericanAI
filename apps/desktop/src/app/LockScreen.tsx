import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Lock, OctagonX } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Monogram, Wordmark } from "@/components/Logo";
import { Button, Field } from "@/components/ui";
import { sessionApi, type SessionState } from "@/lib/api-session";
import { copyText } from "@/lib/clipboard";
import { StopNotSaved } from "@/features/emergency-stop/StopNotSaved";
import { useEmergencyStop, useSetEmergencyStop } from "@/lib/queries";
import { newPassphraseProblem } from "@/lib/session";
import { t, useT } from "@/lib/i18n";

/**
 * Shown instead of the app while the app lock is on and nobody is signed in.
 * The backend refuses every other command in this state (src-tauri gate.rs);
 * only signing in and the emergency stop work here.
 */
export function LockScreen({ state }: { state: SessionState }) {
  useT();
  const client = useQueryClient();
  const [mode, setMode] = useState<"unlock" | "recover">("unlock");
  const [newCode, setNewCode] = useState<string | null>(null);
  const candidates = state.candidates;
  const [userId, setUserId] = useState<string | null>(candidates.length === 1 ? (candidates[0]?.id ?? null) : null);
  const signedIn = () => void client.invalidateQueries();

  if (newCode) {
    return (
      <LockFrame>
        <h1>{t("app.saveRecoveryCode")}</h1>
        <p className="muted">{t("app.saveRecoveryCodeBody")}</p>
        <p className="mono selectable recovery-code">{newCode}</p>
        <div className="toolbar">
          <Button onClick={() => void copyText(newCode, t("app.recoveryCodeCopied"))}>{t("app.copy")}</Button>
          <Button variant="primary" onClick={() => { setNewCode(null); signedIn(); }}>
            {t("app.iHaveSavedIt")}
          </Button>
        </div>
      </LockFrame>
    );
  }

  return (
    <LockFrame>
      <h1>
        <Lock size={18} aria-hidden /> {t("app.locked")}
      </h1>
      {candidates.length > 1 && (
        <Field label={t("app.whoIsSigningIn")}>
          {(p) => (
            <select className="select" value={userId ?? ""} onChange={(e) => setUserId(e.target.value || null)} {...p}>
              <option value="">{t("app.choose")}</option>
              {candidates.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.display_name}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      {candidates.length === 1 && <p className="muted">{t("app.signedOut", { name: candidates[0]?.display_name ?? "" })}</p>}
      {mode === "unlock" ? <UnlockForm userId={userId} onDone={signedIn} onForgot={() => setMode("recover")} /> : <RecoverForm userId={userId} onDone={setNewCode} onBack={() => setMode("unlock")} />}
      <StopControl />
    </LockFrame>
  );
}

function LockFrame({ children }: { children: React.ReactNode }) {
  return (
    <div className="lock-screen">
      <div className="brand">
        <Monogram size={28} />
        <Wordmark />
      </div>
      {children}
    </div>
  );
}

function UnlockForm({ userId, onDone, onForgot }: { userId: string | null; onDone: () => void; onForgot: () => void }) {
  const [passphrase, setPassphrase] = useState("");
  const unlock = useMutation({
    mutationFn: () => sessionApi.unlock(userId, passphrase),
    onSuccess: () => {
      setPassphrase("");
      onDone();
    },
    onError: () => setPassphrase(""),
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (passphrase !== "") unlock.mutate();
  };
  return (
    <form className="form" onSubmit={submit} noValidate>
      <Field label={t("app.passphrase")} error={unlock.error?.message ?? null}>
        {(p) => <input className="input" type="password" autoComplete="current-password" autoFocus value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
      </Field>
      <div className="toolbar">
        <Button variant="primary" type="submit" busy={unlock.isPending} disabled={passphrase === ""}>
          {t("app.unlock")}
        </Button>
        <button type="button" className="link-btn" onClick={onForgot}>
          {t("app.forgotPassphrase")}
        </button>
      </div>
    </form>
  );
}

function RecoverForm({ userId, onDone, onBack }: { userId: string | null; onDone: (code: string) => void; onBack: () => void }) {
  const [code, setCode] = useState("");
  const [passphrase, setPassphrase] = useState("");
  const [repeat, setRepeat] = useState("");
  const [tried, setTried] = useState(false);
  const problem = newPassphraseProblem(passphrase, repeat);
  const recover = useMutation({
    mutationFn: () => sessionApi.recover(userId, code.trim(), passphrase),
    onSuccess: (r) => {
      setCode("");
      setPassphrase("");
      setRepeat("");
      onDone(r.recovery_code);
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    setTried(true);
    if (!problem && code.trim() !== "") recover.mutate();
  };
  return (
    <form className="form" onSubmit={submit} noValidate>
      <p className="muted">{t("app.recoverIntro")}</p>
      <Field label={t("app.recoveryCode")} error={recover.error?.message ?? null}>
        {(p) => <input className="input mono" autoComplete="off" spellCheck={false} value={code} onChange={(e) => setCode(e.target.value)} {...p} />}
      </Field>
      <Field label={t("app.newPassphrase")}>
        {(p) => <input className="input" type="password" autoComplete="new-password" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
      </Field>
      <Field label={t("app.repeatPassphrase")} error={tried ? problem : null}>
        {(p) => <input className="input" type="password" autoComplete="new-password" value={repeat} onChange={(e) => setRepeat(e.target.value)} {...p} />}
      </Field>
      <div className="toolbar">
        <Button variant="primary" type="submit" busy={recover.isPending}>
          {t("app.setPassphraseUnlock")}
        </Button>
        <button type="button" className="link-btn" onClick={onBack}>
          {t("app.back")}
        </button>
      </div>
    </form>
  );
}

/** The emergency stop works on the lock screen too; releasing it needs signing in. */
function StopControl() {
  const stop = useEmergencyStop();
  const setStop = useSetEmergencyStop();
  if (stop.data?.engaged) {
    return (
      <p className="note note-warn">
        <OctagonX size={13} aria-hidden />
        <span>
          {t("app.stopEngagedSignIn")}
          <StopNotSaved state={stop.data} />
        </span>
      </p>
    );
  }
  return (
    <Button variant="danger" icon={OctagonX} onClick={() => setStop.mutate(true)} busy={setStop.isPending}>
      {t("app.stopHaltAll")}
    </Button>
  );
}

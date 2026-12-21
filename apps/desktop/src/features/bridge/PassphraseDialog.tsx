import { useMutation } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field } from "@/components/ui";
import { sessionApi } from "@/lib/api-session";
import { useT } from "@/lib/i18n";
import type { BridgeAction } from "./useBridge";

/** Linking computers asks for the app's passphrase again when one is set, then goes on. */
export function PassphraseDialog({ action }: { action: BridgeAction }) {
  const t = useT();
  const [passphrase, setPassphrase] = useState("");
  const check = useMutation({
    mutationFn: () => sessionApi.reauthenticate(passphrase),
    onSuccess: action.retry,
    onSettled: () => setPassphrase(""),
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (passphrase) check.mutate();
  };
  return (
    <Dialog open={action.asksPassphrase} onClose={action.reset} title={t("bridge.passphrase.title")} size="sm">
      <form className="bridge-form" onSubmit={submit}>
        <Field label={t("backups.appPassphrase")} hint={t("bridge.passphrase.hint")} error={check.error?.message ?? null}>
          {(p) => <input className="input" type="password" autoComplete="current-password" data-autofocus value={passphrase} onChange={(e) => setPassphrase(e.target.value)} {...p} />}
        </Field>
        <div className="toolbar">
          <Button type="submit" variant="primary" busy={check.isPending || action.busy} disabled={!passphrase}>
            {t("bridge.passphrase.go")}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}

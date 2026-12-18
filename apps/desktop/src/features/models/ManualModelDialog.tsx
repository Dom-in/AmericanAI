import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field } from "@/components/ui";
import { api, type ProviderAccount } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** Register a model id the provider does not list (some providers have no listing endpoint). */
export function ManualModelDialog({ accounts, onClose, initialAccountId }: { accounts: readonly ProviderAccount[]; onClose: () => void; initialAccountId?: string }) {
  const t = useT();
  const client = useQueryClient();
  const [accountId, setAccountId] = useState(initialAccountId ?? accounts[0]?.id ?? "");
  const [modelId, setModelId] = useState("");
  const [submitted, setSubmitted] = useState(false);

  const add = useMutation({
    mutationFn: () => api.modelAddManual(accountId, modelId.trim()),
    onSuccess: async () => {
      // Manual registration emits no backend event, so refresh the registry here.
      await client.invalidateQueries({ queryKey: queryKeys.models });
      toast("success", t("models.registered"), t("models.registeredBody"));
      onClose();
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (accountId && modelId.trim()) add.mutate();
  };

  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={t("models.manualTitle")}
      description={t("models.manualDesc")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" type="submit" form="manual-model-form" busy={add.isPending}>
            {t("models.registerModel")}
          </Button>
        </>
      }
    >
      <form id="manual-model-form" className="form" onSubmit={submit} noValidate>
        <Field label={t("models.account")}>
          {(p) => (
            <select className="select" value={accountId} onChange={(e) => setAccountId(e.target.value)} {...p}>
              {accounts.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.display_name}
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field label={t("models.modelId")} error={submitted && !modelId.trim() ? t("models.modelIdError") : null} hint={t("models.modelIdHint")}>
          {(p) => <input className="input mono" spellCheck={false} value={modelId} onChange={(e) => setModelId(e.target.value)} autoFocus {...p} />}
        </Field>
        {add.error && (
          <p className="field-error selectable" role="alert">
            {add.error.message}
          </p>
        )}
      </form>
    </Dialog>
  );
}

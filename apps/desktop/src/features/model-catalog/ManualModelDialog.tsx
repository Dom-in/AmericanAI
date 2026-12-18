/**
 * "Add model manually" (and edit) for providers whose model list cannot be
 * read. Capabilities the owner does not set stay unknown.
 */
import { useEffect, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field } from "@/components/ui";
import { localizeTable, useT } from "@/lib/i18n";
import { CAPABILITY_LABEL, EMPTY_MANUAL_FORM, providerLabel, isEmptyPatch, manualFormFrom, toManualModel, toManualPatch, validateManual, type ManualForm } from "./logic";
import { CAPABILITIES, PROVIDER_KINDS, type AccountOption, type CatalogEntry, type ManualModel, type ManualPatch, type ProviderKind, type Scope, type Support } from "./types";

export interface ManualModelDialogProps {
  open: boolean;
  /** Edit this manual entry; absent to add a new one. */
  entry?: CatalogEntry | null;
  accounts: AccountOption[];
  onClose: () => void;
  onAdd: (scope: Scope, model: ManualModel) => Promise<void>;
  onEdit: (entry: CatalogEntry, patch: ManualPatch) => Promise<void>;
}

const SUPPORT_CHOICES: { value: Support; label: string }[] = [
  { value: "unknown", label: "Not sure" },
  { value: "yes", label: "Yes" },
  { value: "no", label: "No" },
];
localizeTable({ notSure: SUPPORT_CHOICES[0]!, yes: SUPPORT_CHOICES[1]!, no: SUPPORT_CHOICES[2]! }, "modelCatalog.choice", ["label"]);

export function ManualModelDialog({ open, entry, accounts, onClose, onAdd, onEdit }: ManualModelDialogProps) {
  const t = useT();
  const editing = entry ?? null;
  const [form, setForm] = useState<ManualForm>(EMPTY_MANUAL_FORM);
  const [provider, setProvider] = useState<ProviderKind>("custom");
  const [accountId, setAccountId] = useState<string>("");
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setForm(editing ? manualFormFrom(editing) : EMPTY_MANUAL_FORM);
    setProvider(editing?.provider ?? "custom");
    setAccountId(editing?.account_id ?? "");
    setTouched(false);
    setBusy(false);
    setFailure(null);
  }, [open, editing]);

  const errors = validateManual(form);
  const shown = touched ? errors : {};
  const providerAccounts = accounts.filter((a) => a.provider === provider);
  const patch = editing ? toManualPatch(editing, form) : null;
  const unchanged = patch != null && isEmptyPatch(patch);

  async function submit() {
    setTouched(true);
    if (Object.keys(errors).length > 0) return;
    setBusy(true);
    setFailure(null);
    try {
      if (editing && patch) await onEdit(editing, patch);
      else {
        const scope: Scope = accountId ? { kind: "account", id: accountId, provider } : { kind: "provider", provider };
        await onAdd(scope, toManualModel(form));
      }
      onClose();
    } catch (e) {
      setFailure(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const setCap = (c: (typeof CAPABILITIES)[number], s: Support) => setForm((f) => ({ ...f, capabilities: { ...f.capabilities, [c]: s } }));

  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={editing ? t("modelCatalog.editTitle", { name: editing.display_name }) : t("modelCatalog.addManually")}
      description={editing ? t("modelCatalog.editDescription") : t("modelCatalog.addDescription")}
      size="lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" busy={busy} disabled={unchanged} onClick={() => void submit()}>
            {editing ? t("modelCatalog.saveChanges") : t("modelCatalog.addModel")}
          </Button>
        </>
      }
    >
      <form
        className="mc-form"
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
      >
        {!editing && (
          <div className="mc-form-row">
            <Field label={t("modelCatalog.provider")}>
              {(p) => (
                <select
                  {...p}
                  className="select"
                  value={provider}
                  onChange={(e) => {
                    setProvider(e.target.value as ProviderKind);
                    setAccountId("");
                  }}
                >
                  {PROVIDER_KINDS.map((k) => (
                    <option key={k} value={k}>
                      {providerLabel(k)}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <Field label={t("modelCatalog.account")} hint={providerAccounts.length === 0 ? t("modelCatalog.noAccountsHint") : undefined}>
              {(p) => (
                <select {...p} className="select" value={accountId} onChange={(e) => setAccountId(e.target.value)}>
                  <option value="">{t("modelCatalog.everyAccount")}</option>
                  {providerAccounts.map((a) => (
                    <option key={a.id} value={a.id}>
                      {a.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
        )}
        <div className="mc-form-row">
          <Field label={t("modelCatalog.modelId")} error={shown.model_id} hint={editing ? t("modelCatalog.modelIdHint") : undefined}>
            {(p) => <input {...p} className="input mono" value={form.model_id} readOnly={!!editing} autoComplete="off" spellCheck={false} onChange={(e) => setForm({ ...form, model_id: e.target.value })} onBlur={() => setTouched(true)} />}
          </Field>
          <Field label={t("modelCatalog.displayName")} optional hint={t("modelCatalog.displayNameHint")}>
            {(p) => <input {...p} className="input" value={form.display_name} onChange={(e) => setForm({ ...form, display_name: e.target.value })} />}
          </Field>
        </div>
        <div className="mc-form-row">
          <Field label={t("modelCatalog.contextWindow")} optional error={shown.context_window} hint={t("modelCatalog.contextHint")}>
            {(p) => <input {...p} className="input" inputMode="numeric" value={form.context_window} onChange={(e) => setForm({ ...form, context_window: e.target.value })} />}
          </Field>
          <Field label={t("modelCatalog.maxOutputTokens")} optional error={shown.max_output_tokens}>
            {(p) => <input {...p} className="input" inputMode="numeric" value={form.max_output_tokens} onChange={(e) => setForm({ ...form, max_output_tokens: e.target.value })} />}
          </Field>
        </div>
        <fieldset className="mc-cap-fieldset">
          <legend>{t("modelCatalog.capsKnown")}</legend>
          <p className="mc-meta">{t("modelCatalog.capsHint")}</p>
          <div className="mc-cap-grid">
            {CAPABILITIES.map((c) => (
              <label key={c} className="mc-cap-choice">
                <span>{CAPABILITY_LABEL[c]}</span>
                <select className="select" value={form.capabilities[c] ?? "unknown"} onChange={(e) => setCap(c, e.target.value as Support)}>
                  {SUPPORT_CHOICES.map((s) => (
                    <option key={s.value} value={s.value}>
                      {s.label}
                    </option>
                  ))}
                </select>
              </label>
            ))}
          </div>
        </fieldset>
        {failure && (
          <p className="field-error" role="alert">
            {failure}
          </p>
        )}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}

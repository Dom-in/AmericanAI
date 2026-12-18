/**
 * Per-model limits: a cap on tokens per request, which companies may use the
 * model, and its priority within the account. Stored by the catalogue and
 * enforced by the router.
 */
import { useEffect, useId, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, Field, Switch } from "@/components/ui";
import { plural, useT } from "@/lib/i18n";
import { isEmptyPatch, limitsFormFrom, toLimitsPatch, validateLimits, type LimitsForm } from "./logic";
import { DEFAULT_PRIORITY, type CatalogEntry, type CompanyOption, type LimitsPatch } from "./types";

export interface LimitsDialogProps {
  entry: CatalogEntry | null;
  /** `null` when the adapter cannot list companies: the company limit is shown but not editable. */
  companies: CompanyOption[] | null;
  onClose: () => void;
  onSave: (entry: CatalogEntry, patch: LimitsPatch) => Promise<void>;
}

export function LimitsDialog({ entry, companies, onClose, onSave }: LimitsDialogProps) {
  const t = useT();
  const [form, setForm] = useState<LimitsForm>({ max_tokens: "", priority: String(DEFAULT_PRIORITY), companies: null });
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const companiesErrorId = `${useId()}-companies-error`;

  useEffect(() => {
    if (!entry) return;
    setForm(limitsFormFrom(entry));
    setBusy(false);
    setFailure(null);
  }, [entry]);

  if (!entry) return null;
  const errors = validateLimits(form);
  const patch = toLimitsPatch(entry, form);
  const invalid = Object.keys(errors).length > 0;

  async function save() {
    if (!entry || invalid) return;
    setBusy(true);
    setFailure(null);
    try {
      await onSave(entry, patch);
      onClose();
    } catch (e) {
      setFailure(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  const restricted = form.companies != null;

  return (
    <Dialog
      open
      onClose={onClose}
      title={t("modelCatalog.limitsFor", { name: entry.display_name })}
      description={t("modelCatalog.limitsDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button variant="primary" busy={busy} disabled={invalid || isEmptyPatch(patch)} onClick={() => void save()}>
            {t("modelCatalog.saveLimits")}
          </Button>
        </>
      }
    >
      <form
        className="mc-form"
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
      >
        <Field label={t("modelCatalog.maxTokens")} optional error={errors.max_tokens} hint={t("modelCatalog.maxTokensHint")}>
          {(p) => <input {...p} className="input" inputMode="numeric" value={form.max_tokens} onChange={(e) => setForm({ ...form, max_tokens: e.target.value })} />}
        </Field>
        <Field label={t("modelCatalog.priority")} error={errors.priority} hint={t("modelCatalog.priorityHint", { n: DEFAULT_PRIORITY })}>
          {(p) => <input {...p} className="input" inputMode="numeric" value={form.priority} onChange={(e) => setForm({ ...form, priority: e.target.value })} />}
        </Field>
        <fieldset className="mc-cap-fieldset">
          <legend>{t("modelCatalog.companies")}</legend>
          {companies == null ? (
            <p className="mc-meta">{entry.settings.allowed_companies == null ? t("modelCatalog.everyCompany") : plural("modelCatalog.limitedTo", entry.settings.allowed_companies.length)}</p>
          ) : (
            <>
              <Switch checked={restricted} onChange={(on) => setForm({ ...form, companies: on ? (entry.settings.allowed_companies ?? []) : null })} label={t("modelCatalog.onlySome")} />
              {restricted && (
                <fieldset className="mc-company-group" aria-describedby={errors.companies ? companiesErrorId : undefined}>
                  <legend className="sr-only">{t("modelCatalog.companiesAllowed")}</legend>
                <ul className="mc-company-list">
                  {companies.map((c) => {
                    const checked = form.companies?.includes(c.id) ?? false;
                    return (
                      <li key={c.id}>
                        <label>
                          <input
                            type="checkbox"
                            checked={checked}
                            onChange={() => setForm({ ...form, companies: checked ? (form.companies ?? []).filter((x) => x !== c.id) : [...(form.companies ?? []), c.id] })}
                          />
                          <span>{c.name}</span>
                        </label>
                      </li>
                    );
                  })}
                  {companies.length === 0 && <li className="mc-meta">{t("modelCatalog.noCompanies")}</li>}
                </ul>
                </fieldset>
              )}
              <p className="field-error" id={companiesErrorId} aria-live="polite">
                {errors.companies ?? ""}
              </p>
            </>
          )}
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

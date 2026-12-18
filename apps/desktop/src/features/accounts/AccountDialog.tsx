import { useMutation } from "@tanstack/react-query";
import { Info, Lock, Search } from "lucide-react";
import { useMemo, useState, type FormEvent } from "react";
import { Dialog } from "@/components/Dialog";
import { ProviderMark } from "@/components/domain";
import { Button, Field, cx } from "@/components/ui";
import { api, type AccountPatch, type ModelEntry, type NewAccount, type ProviderAccount, type ProviderDescriptor, type ProviderKind } from "@/lib/api";
import { parseOptionalNumber } from "@/lib/models";
import { toast } from "@/lib/toast";

interface Props {
  catalog: readonly ProviderDescriptor[];
  /** The account being edited, or `null` to add one. */
  account: ProviderAccount | null;
  /** Models registered for the account being edited (for the default-model choice). */
  models: readonly ModelEntry[];
  onClose: () => void;
  onAdded: (account: ProviderAccount) => void;
}

interface FormState {
  displayName: string;
  baseUrl: string;
  apiKey: string;
  group: string;
  priority: string;
  monthlyLimit: string;
  defaultModel: string;
}

type Errors = Partial<Record<keyof FormState, string>>;

export function validateAccountForm(form: FormState, descriptor: ProviderDescriptor, editing: ProviderAccount | null): Errors {
  const errors: Errors = {};
  if (!form.displayName.trim()) errors.displayName = "Give the account a name.";
  if (descriptor.requires_api_key && !editing && !form.apiKey.trim()) errors.apiKey = `${descriptor.name} requires an API key.`;
  const url = form.baseUrl.trim();
  if (url && !/^https?:\/\/\S+$/i.test(url)) errors.baseUrl = "Enter an http:// or https:// URL.";
  if (!url && !descriptor.default_base_url && descriptor.protocol !== "mock") errors.baseUrl = "This provider has no default address; enter the endpoint URL.";
  if (form.priority.trim() && !/^-?\d+$/.test(form.priority.trim())) errors.priority = "Priority is a whole number.";
  if (parseOptionalNumber(form.monthlyLimit) === "invalid") errors.monthlyLimit = "Enter an amount in US dollars, or leave it empty.";
  return errors;
}

export function AccountDialog({ catalog, account, models, onClose, onAdded }: Props) {
  const editing = account;
  const [kind, setKind] = useState<ProviderKind | null>(editing?.provider ?? null);
  const [filter, setFilter] = useState("");
  const descriptor = catalog.find((d) => d.kind === kind) ?? null;
  const [form, setForm] = useState<FormState>(() => ({
    displayName: editing?.display_name ?? "",
    baseUrl: editing?.base_url ?? "",
    apiKey: "",
    group: editing?.account_group ?? "",
    priority: editing ? String(editing.priority) : "100",
    monthlyLimit: editing?.monthly_limit_usd != null ? String(editing.monthly_limit_usd) : "",
    defaultModel: editing?.default_model ?? "",
  }));
  const [submitted, setSubmitted] = useState(false);
  const set = (key: keyof FormState) => (e: { target: { value: string } }) => setForm((f) => ({ ...f, [key]: e.target.value }));

  const errors = useMemo(() => (descriptor ? validateAccountForm(form, descriptor, editing) : {}), [form, descriptor, editing]);
  const shown = submitted ? errors : {};

  const save = useMutation({
    mutationFn: async (): Promise<{ account: ProviderAccount; added: boolean }> => {
      if (!descriptor) throw new Error("Choose a provider");
      const limit = parseOptionalNumber(form.monthlyLimit);
      const monthly = limit === "invalid" ? null : limit;
      const priority = form.priority.trim() ? Number(form.priority.trim()) : 100;
      if (editing) {
        const patch: AccountPatch = {
          display_name: form.displayName.trim(),
          base_url: form.baseUrl.trim() || null,
          account_group: form.group.trim() || null,
          priority,
          monthly_limit_usd: monthly,
          default_model: form.defaultModel || null,
        };
        // Only send a key when the user typed a replacement.
        if (form.apiKey.trim()) patch.api_key = form.apiKey.trim();
        return { account: await api.accountUpdate(editing.id, patch), added: false };
      }
      const input: NewAccount = {
        provider: descriptor.kind,
        display_name: form.displayName.trim(),
        base_url: form.baseUrl.trim() || null,
        api_key: form.apiKey.trim() || null,
        account_group: form.group.trim() || null,
        priority,
        monthly_limit_usd: monthly,
      };
      return { account: await api.accountAdd(input), added: true };
    },
    onSuccess: ({ account: saved, added }) => {
      onClose();
      if (added) onAdded(saved);
      else toast("success", "Account updated");
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    if (Object.keys(errors).length === 0) save.mutate();
  };

  const choose = (d: ProviderDescriptor) => {
    setKind(d.kind);
    setSubmitted(false);
    save.reset();
    setForm((f) => ({ ...f, displayName: f.displayName || d.name.replace(/\s*\(.*\)$/, ""), baseUrl: "" }));
  };

  const visible = catalog.filter((d) => `${d.name} ${d.notes}`.toLowerCase().includes(filter.trim().toLowerCase()));
  const groups: { label: string; items: ProviderDescriptor[] }[] = [
    { label: "Cloud APIs", items: visible.filter((d) => !d.local && d.kind !== "custom") },
    { label: "On this machine", items: visible.filter((d) => d.local && d.kind !== "mock") },
    { label: "Other", items: visible.filter((d) => d.kind === "custom" || d.kind === "mock") },
  ].filter((g) => g.items.length > 0);

  const formId = "account-form";
  return (
    <Dialog
      open
      onClose={onClose}
      title={editing ? `Edit ${editing.display_name}` : "Add an AI account"}
      description={editing ? descriptor?.name : "Choose how to reach models, then enter the connection details."}
      size={editing ? "md" : "lg"}
      footer={
        descriptor && (
          <>
            {!editing && <span className="dialog-foot-spread faint">The connection is tested as soon as the account is saved.</span>}
            <Button variant="ghost" onClick={onClose}>
              Cancel
            </Button>
            <Button variant="primary" type="submit" form={formId} busy={save.isPending}>
              {editing ? "Save changes" : "Add and test"}
            </Button>
          </>
        )
      }
    >
      <div className={cx("account-dialog", editing && "is-editing")}>
        {!editing && (
          <div className="provider-picker">
            <div className="search">
              <Search size={14} aria-hidden />
              <input className="input" placeholder="Filter providers" value={filter} onChange={(e) => setFilter(e.target.value)} aria-label="Filter providers" autoFocus />
            </div>
            <div className="provider-list" role="listbox" aria-label="Provider">
              {groups.map((g) => (
                <div key={g.label} role="group" aria-label={g.label}>
                  <div className="provider-list-label">{g.label}</div>
                  {g.items.map((d) => (
                    <button key={d.kind} type="button" role="option" aria-selected={d.kind === kind} className={cx("provider-option", d.kind === kind && "is-selected")} onClick={() => choose(d)}>
                      {d.name}
                    </button>
                  ))}
                </div>
              ))}
              {groups.length === 0 && <p className="faint provider-list-empty">No provider matches.</p>}
            </div>
          </div>
        )}

        {descriptor ? (
          <form id={formId} className="form" onSubmit={submit} noValidate>
            <div className="provider-summary">
              <div className="provider-title">
                <h3>{descriptor.name}</h3>
                <ProviderMark descriptor={descriptor} />
              </div>
              <p className="note note-accent">
                <Info size={13} aria-hidden />
                <span>{descriptor.notes}</span>
              </p>
            </div>

            <Field label="Account name" error={shown.displayName} hint="How this account appears across the app. Use it to tell several accounts of one provider apart.">
              {(p) => <input className="input" value={form.displayName} onChange={set("displayName")} {...p} />}
            </Field>

            {(descriptor.requires_api_key || descriptor.protocol === "open_ai_chat") && descriptor.kind !== "mock" && (
              <Field
                label="API key"
                optional={!descriptor.requires_api_key || !!editing}
                error={shown.apiKey}
                hint={
                  <span className="key-hint">
                    <Lock size={11} aria-hidden />
                    {editing?.has_secret
                      ? "A key is stored. It cannot be displayed; enter a new one only to replace it."
                      : "Saved to the operating system's credential store. It is never written to the database and cannot be read back in the app."}
                  </span>
                }
              >
                {(p) => (
                  <input className="input mono" type="password" autoComplete="off" spellCheck={false} placeholder={editing?.has_secret ? "•••••••• stored" : descriptor.requires_api_key ? "" : "Only if the server requires one"} value={form.apiKey} onChange={set("apiKey")} {...p} />
                )}
              </Field>
            )}

            {descriptor.protocol !== "mock" && (
              <Field
                label="Base URL"
                optional={!!descriptor.default_base_url}
                error={shown.baseUrl}
                hint={descriptor.default_base_url ? `Leave empty to use the default: ${descriptor.default_base_url}` : "The endpoint that serves the OpenAI Chat Completions API, usually ending in /v1."}
              >
                {(p) => <input className="input mono" spellCheck={false} placeholder={descriptor.default_base_url ?? "https://"} value={form.baseUrl} onChange={set("baseUrl")} {...p} />}
              </Field>
            )}

            <div className="form-row form-row-3">
              <Field label="Group" optional hint="A label for related accounts, e.g. a team or billing owner. Routing does not use it yet.">
                {(p) => <input className="input" value={form.group} onChange={set("group")} {...p} />}
              </Field>
              <Field label="Priority" error={shown.priority} hint="Lower is tried first when the router chooses an account or falls back. Default 100.">
                {(p) => <input className="input num" inputMode="numeric" value={form.priority} onChange={set("priority")} {...p} />}
              </Field>
              <Field label="Monthly limit (USD)" optional error={shown.monthlyLimit} hint="Once this month's recorded cost reaches it, the router stops using this account.">
                {(p) => <input className="input num" inputMode="decimal" placeholder="none" value={form.monthlyLimit} onChange={set("monthlyLimit")} {...p} />}
              </Field>
            </div>

            {editing && (
              <Field label="Preferred model" optional hint={models.length === 0 ? "No models are registered for this account yet. Test the connection to list them." : "Automatic lets the router choose among this account's models for each request."}>
                {(p) => (
                  <select className="select" value={form.defaultModel} onChange={set("defaultModel")} disabled={models.length === 0 && !form.defaultModel} {...p}>
                    <option value="">Automatic</option>
                    {form.defaultModel && !models.some((m) => m.info.model_id === form.defaultModel) && <option value={form.defaultModel}>{form.defaultModel} (not in the current listing)</option>}
                    {models.map((m) => (
                      <option key={m.info.model_id} value={m.info.model_id}>
                        {m.info.display_name}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
            )}

            {save.error && (
              <p className="field-error selectable" role="alert">
                {save.error.message}
              </p>
            )}
          </form>
        ) : (
          <div className="provider-empty">
            <p className="muted">Choose a provider on the left.</p>
            <p className="faint">Cloud APIs need a key issued by the provider. Local servers and the mock provider need none.</p>
          </div>
        )}
      </div>
    </Dialog>
  );
}

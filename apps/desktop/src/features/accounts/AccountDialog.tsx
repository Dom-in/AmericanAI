import { useMutation } from "@tanstack/react-query";
import { Info, Lock, Search } from "lucide-react";
import { useEffect, useId, useMemo, useState, type FormEvent, type ReactNode } from "react";
import { Dialog } from "@/components/Dialog";
import { ProviderMark } from "@/components/domain";
import { Button, Field, cx } from "@/components/ui";
import { providerNote } from "@/lib/providerNotes";
import { PAIRED_DEVICE, api, type AccountPatch, type ModelEntry, type NewAccount, type ProviderAccount, type ProviderDescriptor, type ProviderKind } from "@/lib/api";
import { listingTestBilling, testBillingText } from "@/lib/api-connection";
import { debouncedAnnouncer, resultCountText } from "@/lib/announce";
import { parseOptionalNumber } from "@/lib/models";
import { cycleIndex } from "@/lib/palette";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import "./accounts.css";

interface Props {
  catalog: readonly ProviderDescriptor[];
  /** The account being edited, or `null` to add one. */
  account: ProviderAccount | null;
  /** Models registered for the account being edited (for the default-model choice). */
  models: readonly ModelEntry[];
  onClose: () => void;
  onAdded: (account: ProviderAccount) => void;
  /** Signing in with an own account, offered beside the services until one is chosen. */
  signIn?: ReactNode;
}

const CHATGPT_PLAN = "chat_gpt_plan";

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
  if (!form.displayName.trim()) errors.displayName = tt("accounts.nameRequired");
  if (descriptor.requires_api_key && !editing && !form.apiKey.trim()) errors.apiKey = tt("accounts.requiresKey", { name: descriptor.name });
  const url = form.baseUrl.trim();
  if (url && !/^https?:\/\/\S+$/i.test(url)) errors.baseUrl = tt("accounts.urlInvalid");
  if (!url && !descriptor.default_base_url && descriptor.protocol !== "mock") errors.baseUrl = tt("accounts.urlRequired");
  if (form.priority.trim() && !/^-?\d+$/.test(form.priority.trim())) errors.priority = tt("accounts.priorityInvalid");
  if (parseOptionalNumber(form.monthlyLimit) === "invalid") errors.monthlyLimit = tt("companies.budgetInvalid");
  return errors;
}

export function AccountDialog({ catalog, account, models, onClose, onAdded, signIn }: Props) {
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
  // Everything with a working default sits under "More options"; editing is where those are changed.
  const [more, setMore] = useState(editing !== null);
  const set = (key: keyof FormState) => (e: { target: { value: string } }) => setForm((f) => ({ ...f, [key]: e.target.value }));

  const errors = useMemo(() => (descriptor ? validateAccountForm(form, descriptor, editing) : {}), [form, descriptor, editing]);
  const shown = submitted ? errors : {};

  const save = useMutation({
    mutationFn: async (): Promise<{ account: ProviderAccount; added: boolean }> => {
      if (!descriptor) throw new Error(tt("accounts.chooseProvider"));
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
      else toast("success", tt("accounts.updated"));
    },
  });

  const submit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(true);
    // A problem in a closed section would be invisible.
    if (errors.priority || errors.monthlyLimit || (errors.baseUrl && descriptor?.default_base_url)) setMore(true);
    if (Object.keys(errors).length === 0) save.mutate();
  };

  const choose = (d: ProviderDescriptor) => {
    setKind(d.kind);
    setSubmitted(false);
    save.reset();
    setForm((f) => ({ ...f, displayName: f.displayName || d.name.replace(/\s*\(.*\)$/, ""), baseUrl: "" }));
  };

  // These have no key and no address: a ChatGPT plan is connected by signing in, another PC by linking it.
  const visible = catalog.filter((d) => d.kind !== CHATGPT_PLAN && d.kind !== PAIRED_DEVICE && `${d.name} ${providerNote(d)}`.toLowerCase().includes(filter.trim().toLowerCase()));
  const groups: { label: string; items: ProviderDescriptor[] }[] = [
    { label: tt("accounts.group.cloud"), items: visible.filter((d) => !d.local && d.kind !== "custom") },
    { label: tt("accounts.group.local"), items: visible.filter((d) => d.local && d.kind !== "mock") },
    { label: tt("accounts.group.other"), items: visible.filter((d) => d.kind === "custom" || d.kind === "mock") },
  ].filter((g) => g.items.length > 0);

  // The filter box is a combobox over the provider list: arrows move, Enter chooses.
  const ordered = groups.flatMap((g) => g.items);
  const [active, setActive] = useState(-1);
  useEffect(() => setActive(-1), [filter]);
  const activeIndex = active >= 0 ? active : Math.max(0, ordered.findIndex((d) => d.kind === kind));
  const activeProvider = ordered[activeIndex];
  const listId = useId();
  const optionId = (k: string) => `${listId}-${k}`.replace(/[^\w-]/g, "_");
  const [countAnnouncer] = useState(() => debouncedAnnouncer(400));
  useEffect(() => {
    if (filter.trim() === "") return countAnnouncer.cancel();
    countAnnouncer.push(resultCountText(ordered.length, "provider"));
  }, [filter, ordered.length, countAnnouncer]);
  useEffect(() => () => countAnnouncer.cancel(), [countAnnouncer]);

  const formId = "account-form";
  // With no default address the owner must give one, so it is asked up front.
  const needsAddress = descriptor !== null && descriptor.protocol !== "mock" && !descriptor.default_base_url;
  const addressField = descriptor && descriptor.kind !== CHATGPT_PLAN && (
    <Field
      label={tt("accounts.baseUrl")}
      optional={!!descriptor.default_base_url}
      error={shown.baseUrl}
      hint={descriptor.default_base_url ? tt("accounts.baseUrlDefault", { url: descriptor.default_base_url }) : tt("accounts.baseUrlHint")}
    >
      {(p) => <input className="input mono" spellCheck={false} placeholder={descriptor.default_base_url ?? "https://"} value={form.baseUrl} onChange={set("baseUrl")} {...p} />}
    </Field>
  );
  return (
    <Dialog
      open
      onClose={onClose}
      title={editing ? tt("org.editEmployee", { name: editing.display_name }) : tt("accounts.addTitle")}
      description={editing ? descriptor?.name : tt("accounts.addDesc")}
      size={editing ? "md" : "lg"}
      footer={
        descriptor && (
          <>
            {!editing && <span className="dialog-foot-spread faint">{`${tt("accounts.testedOnSave")} ${testBillingText(listingTestBilling(descriptor))}.`}</span>}
            <Button variant="ghost" onClick={onClose}>
              {tt("common.cancel")}
            </Button>
            <Button variant="primary" type="submit" form={formId} busy={save.isPending}>
              {editing ? tt("accounts.saveChanges") : tt("accounts.addAndTest")}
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
              <input
                className="input"
                placeholder={tt("accounts.filterProviders")}
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                aria-label={tt("accounts.provider")}
                role="combobox"
                aria-expanded
                aria-autocomplete="list"
                aria-controls={listId}
                aria-activedescendant={activeProvider ? optionId(activeProvider.kind) : undefined}
                autoFocus
                spellCheck={false}
                onKeyDown={(e) => {
                  if (ordered.length === 0) return;
                  const step = (to: number) => {
                    e.preventDefault();
                    setActive(to);
                  };
                  if (e.key === "ArrowDown") step(cycleIndex(activeIndex, 1, ordered.length));
                  else if (e.key === "ArrowUp") step(cycleIndex(activeIndex, -1, ordered.length));
                  else if (e.key === "Home" && (e.ctrlKey || filter === "")) step(0);
                  else if (e.key === "End" && (e.ctrlKey || filter === "")) step(ordered.length - 1);
                  else if (e.key === "Enter" && activeProvider) {
                    e.preventDefault();
                    choose(activeProvider);
                  }
                }}
              />
            </div>
            <div className="provider-list" id={listId} role="listbox" aria-label={tt("accounts.providers")}>
              {groups.map((g) => (
                <div key={g.label} role="group" aria-label={g.label}>
                  <div className="provider-list-label" aria-hidden>
                    {g.label}
                  </div>
                  {g.items.map((d) => (
                    <div
                      key={d.kind}
                      id={optionId(d.kind)}
                      role="option"
                      aria-selected={d.kind === kind}
                      className={cx("provider-option", d.kind === kind && "is-selected", d === activeProvider && "is-active")}
                      onMouseDown={(e) => e.preventDefault()}
                      onClick={() => {
                        setActive(ordered.indexOf(d));
                        choose(d);
                      }}
                    >
                      {d.name}
                    </div>
                  ))}
                </div>
              ))}
            </div>
            {groups.length === 0 && <p className="faint provider-list-empty">{tt("accounts.noProviderMatch")}</p>}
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
                <span>{providerNote(descriptor)}</span>
              </p>
            </div>

            {(descriptor.requires_api_key || descriptor.protocol === "open_ai_chat") && descriptor.kind !== "mock" && (
              <Field
                label={tt("accounts.apiKey")}
                optional={!descriptor.requires_api_key || !!editing}
                error={shown.apiKey}
                hint={
                  <span className="key-hint">
                    <Lock size={11} aria-hidden />
                    {editing?.has_secret
                      ? tt("accounts.keyStoredHint")
                      : tt("accounts.keySaveHint")}
                  </span>
                }
              >
                {(p) => (
                  <input className="input mono" type="password" autoComplete="off" spellCheck={false} placeholder={editing?.has_secret ? `•••••••• ${tt("accounts.stored")}` : descriptor.requires_api_key ? "" : tt("accounts.onlyIfRequired")} value={form.apiKey} onChange={set("apiKey")} {...p} />
                )}
              </Field>
            )}

            {needsAddress && addressField}

            <Field label={tt("accounts.accountName")} error={shown.displayName} hint={tt("accounts.accountNameHint")}>
              {(p) => <input className="input" value={form.displayName} onChange={set("displayName")} {...p} />}
            </Field>

            <details className="account-options" open={more} onToggle={(e) => setMore(e.currentTarget.open)}>
              <summary>{tt("connectAi.moreOptions")}</summary>
              <div className="form">
                {!needsAddress && descriptor.protocol !== "mock" && addressField}
                <div className="form-row form-row-3">
                  <Field label={tt("accounts.group")} optional hint={tt("accounts.groupHint")}>
                    {(p) => <input className="input" value={form.group} onChange={set("group")} {...p} />}
                  </Field>
                  <Field label={tt("accounts.priority")} error={shown.priority} hint={tt("accounts.priorityHint")}>
                    {(p) => <input className="input num" inputMode="numeric" value={form.priority} onChange={set("priority")} {...p} />}
                  </Field>
                  <Field label={tt("accounts.monthlyLimit")} optional error={shown.monthlyLimit} hint={tt("accounts.monthlyLimitHint")}>
                    {(p) => <input className="input num" inputMode="decimal" placeholder={tt("reviews.noneLower")} value={form.monthlyLimit} onChange={set("monthlyLimit")} {...p} />}
                  </Field>
                </div>

                {editing && (
                  <Field label={tt("accounts.preferredModel")} optional hint={models.length === 0 ? tt("accounts.noModelsYet") : tt("accounts.automaticHint")}>
                    {(p) => (
                      <select className="select" value={form.defaultModel} onChange={set("defaultModel")} disabled={models.length === 0 && !form.defaultModel} {...p}>
                        <option value="">{tt("accounts.automatic")}</option>
                        {form.defaultModel && !models.some((m) => m.info.model_id === form.defaultModel) && <option value={form.defaultModel}>{tt("connectAi.notListed", { model: form.defaultModel })}</option>}
                        {models.map((m) => (
                          <option key={m.info.model_id} value={m.info.model_id}>
                            {m.info.display_name}
                          </option>
                        ))}
                      </select>
                    )}
                  </Field>
                )}
              </div>
            </details>

            {save.error && (
              <p className="field-error selectable" role="alert">
                {save.error.message}
              </p>
            )}
          </form>
        ) : (
          <div className="provider-empty">
            <p className="muted">{tt("accounts.chooseOnLeft")}</p>
            <p className="faint">{tt("accounts.keyNeedNote")}</p>
            {signIn}
          </div>
        )}
      </div>
    </Dialog>
  );
}

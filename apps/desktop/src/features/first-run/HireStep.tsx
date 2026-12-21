/** Step 3: the suggested first employee on one card, and "Start". */
import { Hourglass, ShieldCheck, Sparkles, Wallet } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Button, Field } from "@/components/ui";
import type { Company } from "@/lib/api";
import { t } from "@/lib/i18n";
import { costNote } from "./ConnectStep";
import type { StartOption } from "./flow";

export interface HireValues {
  name: string;
  title: string;
  company: string;
}

export interface HireStepProps extends HireValues {
  /** null: no AI yet; the employee's work waits until one is connected. */
  model: StartOption | null;
  models: readonly StartOption[];
  busy: boolean;
  /** Companies there are already; undefined until they are loaded. */
  companies?: readonly Pick<Company, "name" | "policy">[];
  /** They could not be loaded: tries again. */
  onCompanies?: () => void;
  /** Rendering tests: start with the details open. */
  initialDetails?: boolean;
  onChange: (patch: Partial<HireValues>) => void;
  onModel: (m: StartOption | null) => void;
  onStart: () => void;
  onBack: () => void;
}

/** `PERM_EXTERNAL_AGENT`: employees of the company may work through vendor apps. */
const EXTERNAL_APPS = "external_agent.run";

const keyOf = (m: StartOption) => `${m.account_id}\n${m.model_id}`;
const LATER = "later";

/** What the owner reads for an AI: the trial mode by its plain name, never its model ids. */
export function aiName(m: StartOption): string {
  return m.cost === "test_only" ? t("firstRun.connect.demoAccount") : `${m.display_name} · ${m.account_name}`;
}

/** The AIs to choose from: the trial mode once, as one choice. */
export function aiChoices(models: readonly StartOption[], chosen: StartOption | null): StartOption[] {
  const trial = chosen?.cost === "test_only" ? chosen : models.find((m) => m.cost === "test_only");
  return models.filter((m) => m.cost !== "test_only" || m === trial);
}

/** The lines of the card about the AI: what it answers with and what that costs, or that it waits for one. */
export function AiLines({ model }: { model: StartOption | null }) {
  if (!model)
    return (
      <li>
        <Hourglass size={16} aria-hidden /> {t("firstRun.hire.noAi")}
      </li>
    );
  return (
    <>
      <li>
        <Sparkles size={16} aria-hidden /> {model.cost === "test_only" ? t("firstRun.hire.answersTrial") : t("firstRun.hire.answersWith", { model: model.display_name, account: model.account_name })}
      </li>
      <li>
        <Wallet size={16} aria-hidden /> {costNote(model)}
      </li>
    </>
  );
}

export function HireStep({ name, title, company, model, models, busy, companies, onCompanies, initialDetails = false, onChange, onModel, onStart, onBack }: HireStepProps) {
  const [details, setDetails] = useState(initialDetails);
  // An earlier company with this name is used again, and its policy is changed when it needs to be.
  const changesCompany = model?.ai.kind === "agent" && companies?.some((c) => c.name === company.trim() && !c.policy.allowed_tools.includes(EXTERNAL_APPS));
  // Without the list the line about those rules could be missing, so Start waits for it.
  const unchecked = model?.ai.kind === "agent" && !companies;
  const ready = name.trim() !== "" && title.trim() !== "" && company.trim() !== "";
  return (
    <form
      className="start-form"
      onSubmit={(e) => {
        e.preventDefault();
        if (unchecked) return;
        if (ready) onStart();
        else setDetails(true);
      }}
      noValidate
    >
      <section className="start-card" aria-label={t("firstRun.hire.card")}>
        <header>
          <span className="start-face" aria-hidden>
            {(name.trim()[0] ?? "?").toUpperCase()}
          </span>
          <span>
            <strong>{name}</strong>
            <span>{title}</span>
          </span>
        </header>
        <ul>
          <AiLines model={model} />
          <li>
            <ShieldCheck size={16} aria-hidden /> {t("firstRun.hire.limits")}
          </li>
        </ul>
      </section>
      {details && (
        <div className="start-details">
          <Field label={t("firstRun.hire.name")} error={name.trim() ? null : t("firstRun.hire.missing")}>
            {(p) => <input className="input" maxLength={80} value={name} onChange={(e) => onChange({ name: e.target.value })} {...p} />}
          </Field>
          <Field label={t("firstRun.hire.job")} error={title.trim() ? null : t("firstRun.hire.missing")}>
            {(p) => <input className="input" maxLength={80} value={title} onChange={(e) => onChange({ title: e.target.value })} {...p} />}
          </Field>
          <Field label={t("firstRun.hire.company")} error={company.trim() ? null : t("firstRun.hire.missing")}>
            {(p) => <input className="input" maxLength={80} value={company} onChange={(e) => onChange({ company: e.target.value })} {...p} />}
          </Field>
          <Field label={t("firstRun.hire.ai")}>
            {(p) => (
              <select
                className="select"
                value={model ? keyOf(model) : LATER}
                onChange={(e) => {
                  if (e.target.value === LATER) onModel(null);
                  const m = models.find((x) => keyOf(x) === e.target.value);
                  if (m) onModel(m);
                }}
                {...p}
              >
                {aiChoices(models, model).map((m) => (
                  <option key={keyOf(m)} value={keyOf(m)}>
                    {aiName(m)}
                  </option>
                ))}
                <option value={LATER}>{t("firstRun.hire.later")}</option>
              </select>
            )}
          </Field>
          <p className="start-note">
            <Link to="/companies/new">{t("firstRun.hire.wizard")}</Link>
          </p>
        </div>
      )}
      <div className="start-actions">
        <Button type="submit" variant="primary" busy={busy} why={unchecked && t("whyOff.missing")}>
          {t("firstRun.hire.start")}
        </Button>
        {!details && (
          <Button variant="ghost" onClick={() => setDetails(true)}>
            {t("firstRun.hire.details")}
          </Button>
        )}
        <Button variant="ghost" onClick={onBack} disabled={busy}>
          {t("firstRun.back")}
        </Button>
      </div>
      {model?.ai.kind === "agent" && <p className="start-note">{t("firstRun.hire.allow", { app: model.provider_name, name })}</p>}
      {unchecked && (
        <p className="start-note" role="status">
          {onCompanies ? t("firstRun.hire.companiesFailed") : t("firstRun.hire.checking")}{" "}
          {onCompanies && (
            <button type="button" className="link-btn" onClick={onCompanies}>
              {t("firstRun.fix.retry")}
            </button>
          )}
        </p>
      )}
      {changesCompany && <p className="start-note">{t("firstRun.hire.allowCompany", { app: model.provider_name, company: company.trim() })}</p>}
      {model?.asks_plan && <p className="start-note">{t("firstRun.hire.allowPlan")}</p>}
      <p className="start-note">{t(model ? "firstRun.hire.next" : "firstRun.hire.nextLater")}</p>
    </form>
  );
}

/** Connecting for an employee made without an AI: the chosen AI on one card, and "Connect to <name>". */
export function AttachStep({ name, model, busy, onUse, onBack }: { name: string; model: StartOption; busy: boolean; onUse: () => void; onBack: () => void }) {
  return (
    <div className="start-form">
      <section className="start-card" aria-label={t("firstRun.attach.card")}>
        <header>
          <span className="start-face" aria-hidden>
            {(name.trim()[0] ?? "?").toUpperCase()}
          </span>
          <span>
            <strong>{name}</strong>
          </span>
        </header>
        <ul>
          <AiLines model={model} />
        </ul>
      </section>
      <div className="start-actions">
        <Button variant="primary" busy={busy} onClick={onUse}>
          {t("firstRun.attach.use", { name })}
        </Button>
        <Button variant="ghost" onClick={onBack} disabled={busy}>
          {t("firstRun.attach.other")}
        </Button>
      </div>
      {model.ai.kind === "agent" && <p className="start-note">{t("firstRun.attach.allow", { app: model.provider_name, name })}</p>}
      {model.asks_plan && <p className="start-note">{t("firstRun.attach.allowPlan")}</p>}
      <p className="start-note">{t("firstRun.attach.next", { name })}</p>
    </div>
  );
}

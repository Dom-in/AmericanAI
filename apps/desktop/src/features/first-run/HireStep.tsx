/** Step 3: the suggested first employee on one card, and "Start". */
import { ShieldCheck, Sparkles, Wallet } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Button, Field } from "@/components/ui";
import { t } from "@/lib/i18n";
import { costNote } from "./ConnectStep";
import type { StartOption } from "./flow";

export interface HireValues {
  name: string;
  title: string;
  company: string;
}

export interface HireStepProps extends HireValues {
  model: StartOption;
  models: readonly StartOption[];
  busy: boolean;
  /** Rendering tests: start with the details open. */
  initialDetails?: boolean;
  onChange: (patch: Partial<HireValues>) => void;
  onModel: (m: StartOption) => void;
  onStart: () => void;
  onBack: () => void;
}

const keyOf = (m: StartOption) => `${m.account_id}\n${m.model_id}`;

export function HireStep({ name, title, company, model, models, busy, initialDetails = false, onChange, onModel, onStart, onBack }: HireStepProps) {
  const [details, setDetails] = useState(initialDetails);
  const ready = name.trim() !== "" && title.trim() !== "" && company.trim() !== "";
  return (
    <form
      className="start-form"
      onSubmit={(e) => {
        e.preventDefault();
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
          <li>
            <Sparkles size={16} aria-hidden /> {t("firstRun.hire.answersWith", { model: model.display_name, account: model.account_name })}
          </li>
          <li>
            <Wallet size={16} aria-hidden /> {costNote(model)}
          </li>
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
                value={keyOf(model)}
                onChange={(e) => {
                  const m = models.find((x) => keyOf(x) === e.target.value);
                  if (m) onModel(m);
                }}
                {...p}
              >
                {models.map((m) => (
                  <option key={keyOf(m)} value={keyOf(m)}>
                    {m.display_name} · {m.account_name}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <p className="start-note">
            <Link to="/companies/new">{t("firstRun.hire.wizard")}</Link>
          </p>
        </div>
      )}
      <div className="start-actions">
        <Button type="submit" variant="primary" busy={busy}>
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
      {model.cost === "plan" && <p className="start-note">{t("firstRun.hire.allow", { app: model.provider_name, name })}</p>}
      <p className="start-note">{t("firstRun.hire.next")}</p>
    </form>
  );
}

import { ChevronDown, Pencil, PlugZap, RotateCcw, Trash2 } from "lucide-react";
import { useId, useState } from "react";
import { Link } from "react-router";
import { HealthDetail } from "@/components/domain";
import { Badge, Button, Status, Switch, cx } from "@/components/ui";
import { providerNote } from "@/lib/providerNotes";
import type { ProviderAccount, ProviderDescriptor } from "@/lib/api";
import { plannedTestBilling, testBillingText } from "@/lib/api-connection";
import { formatUsd } from "@/lib/format";
import { t } from "@/lib/i18n";
import { accountState, nextStep, placeOf, stateTone } from "./state";

export interface AccountItemProps {
  account: ProviderAccount;
  descriptor: ProviderDescriptor;
  modelCount: number;
  testing: boolean;
  onTest: () => void;
  onEdit: () => void;
  onRemove: () => void;
  onReset: () => void;
  onToggle: (enabled: boolean) => void;
  /** It cannot be switched on now. */
  locked?: boolean;
  /** Rendering tests: start with the details open. */
  initiallyOpen?: boolean;
}

/** One connected AI: what it is and whether it works; everything else is under Details. */
export function AccountItem({ account: a, descriptor, modelCount, testing, onTest, onEdit, onRemove, onReset, onToggle, locked = false, initiallyOpen = false }: AccountItemProps) {
  const [open, setOpen] = useState(initiallyOpen);
  const id = useId();
  const state = accountState(a, descriptor);
  const step = nextStep(state, a.health.last_error_kind);
  // A ChatGPT plan has no key to enter: its sign-in card says what to do.
  const signInOnly = a.provider === "chat_gpt_plan" && step === "edit";
  const endpoint = a.base_url ?? descriptor.default_base_url;
  const place = placeOf(descriptor, endpoint);
  const hasTrouble = a.health.status === "degraded" || a.health.status === "unavailable";
  const billing = testBillingText(plannedTestBilling(descriptor));
  // Said before the owner clicks Test, as the gateway's test plan decides it: never "free" for a cloud provider.
  const test = (
    <Button size="sm" icon={PlugZap} onClick={onTest} busy={testing} title={t("accounts.testHint")} aria-describedby={`${id}-billing`}>
      {t("accounts.test")}
    </Button>
  );
  const billingNote = (
    <small id={`${id}-billing`} className="faint">
      {billing}
    </small>
  );

  return (
    <li className={cx("account-item", !a.enabled && "is-off")}>
      <div className="account-row">
        <span className="account-mark" aria-hidden>
          {Array.from(place === "practice" ? a.display_name : descriptor.name)[0]}
        </span>
        <div className="account-text">
          <span className="account-title">
            <strong className="truncate">{a.display_name}</strong>
            <Badge tone={place === "practice" ? "warn" : "neutral"}>{t(`connectAi.place.${place}`)}</Badge>
          </span>
          <span className="account-meta">
            {a.display_name !== descriptor.name && place !== "practice" && <span className="truncate">{descriptor.name}</span>}
            <span className="num">{t("connectAi.nModels", { count: modelCount })}</span>
          </span>
        </div>
        <Status tone={stateTone(state)}>{t(`connectAi.state.${state}`)}</Status>
        <Switch compact checked={a.enabled} disabled={locked} onChange={onToggle} label={a.enabled ? t("accounts.disableName", { name: a.display_name }) : t("accounts.enableName", { name: a.display_name })} />
        <button type="button" className="btn btn-ghost btn-sm account-more" aria-expanded={open} aria-controls={`${id}-details`} onClick={() => setOpen(!open)}>
          <span>
            {t("connectAi.details")}
            <span className="sr-only"> {a.display_name}</span>
          </span>
          <ChevronDown size={14} aria-hidden />
        </button>
      </div>

      {step && !open && (hasTrouble || !signInOnly) && (
        <div className="account-next">
          {hasTrouble && (
            <span className="account-problem selectable" title={a.health.last_error ?? undefined}>
              <HealthDetail health={a.health} />
            </span>
          )}
          {signInOnly ? null : step === "test" ? (
            <>
              {test}
              {billingNote}
            </>
          ) : (
            <Button size="sm" variant="primary" onClick={onEdit}>
              {t("connectAi.enterKey")}
            </Button>
          )}
        </div>
      )}

      <div id={`${id}-details`} className="account-details" hidden={!open}>
        {open && (
          <>
            <p className="account-problem selectable">
              <HealthDetail health={a.health} />
              {hasTrouble && a.health.last_error && <span className="muted"> {a.health.last_error}</span>}
            </p>
            <dl className="dl">
              <dt>{t("connectAi.key")}</dt>
              <dd>{keyStatus(a, descriptor)}</dd>
              <dt>{t("connectAi.address")}</dt>
              <dd className="mono selectable">{endpoint ?? (descriptor.protocol === "mock" ? t("accounts.inProcess") : t("accounts.noEndpoint"))}</dd>
              <dt>{t("connectAi.limit")}</dt>
              <dd className="num">{a.monthly_limit_usd == null ? t("connectAi.noLimit") : formatUsd(a.monthly_limit_usd)}</dd>
              <dt>{t("connectAi.order")}</dt>
              <dd className="num">
                {a.priority} <span className="faint">{t("accounts.lowerPreferred")}</span>
              </dd>
              {a.default_model && (
                <>
                  <dt>{t("accounts.preferredModel")}</dt>
                  <dd className="mono selectable">{a.default_model}</dd>
                </>
              )}
              {a.account_group && (
                <>
                  <dt>{t("accounts.group")}</dt>
                  <dd>{a.account_group}</dd>
                </>
              )}
              <dt>{t("connectAi.about")}</dt>
              <dd className="muted">{providerNote(descriptor)}</dd>
            </dl>
            <div className="toolbar">
              {test}
              {billingNote}
              <span className="toolbar-spacer" />
              {hasTrouble && (
                <Button size="sm" variant="ghost" icon={RotateCcw} onClick={onReset}>
                  {t("accounts.clearError")}
                </Button>
              )}
              {place === "otherPc" ? (
                <Link to="/bridge" className="link-btn">
                  {t("connectAi.manageOtherPc")}
                </Link>
              ) : (
                <>
                  <Button size="sm" variant="ghost" icon={Pencil} onClick={onEdit}>
                    {t("connectAi.change")}
                  </Button>
                  <Button size="sm" variant="danger-quiet" icon={Trash2} onClick={onRemove}>
                    {t("accounts.removeAccount")}
                  </Button>
                </>
              )}
            </div>
          </>
        )}
      </div>
    </li>
  );
}

function keyStatus(a: ProviderAccount, d: ProviderDescriptor): string {
  if (a.has_secret) return t("accounts.keyStored");
  if (d.requires_api_key) return t("accounts.keyMissing");
  return t("accounts.noKeyRequired");
}

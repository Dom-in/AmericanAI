/**
 * One provider: status, account count, status page, subscription warning,
 * documented billing facts, and its accounts in priority order.
 */
import { AlertTriangle, ArrowDown, ArrowUp, ChevronDown, ChevronRight, ExternalLink, GripVertical, Plus } from "lucide-react";
import { useEffect, useRef, useState, type DragEvent } from "react";
import { Disclosure } from "@/components/Disclosure";
import { Badge, Button, IconButton, Status, cx } from "@/components/ui";
import { plansNotFor } from "@/lib/providerNotes";
import { announce } from "@/lib/announce";
import { usageLines } from "@/lib/ext-usage";
import { Link } from "react-router";
import { localizeFields, useT } from "@/lib/i18n";
import { AccountDetails, type RunAction } from "./AccountDetails";
import { BillingFacts } from "./BillingFacts";
import { CONNECTION_BADGE, LOGIN_STATE_LABEL, LOGIN_STATE_TONE, accountCountLabel, accountHealth, movedText, notAllowedText, providerStatus, reorderPriorities, subscriptionBanner } from "./logic";
import type { AccountId, ExternalAgent, PriorityUpdate, ProviderAccount, ProviderDashboardApi, ProviderInfo } from "./types";

export interface ProviderCardProps {
  api: ProviderDashboardApi;
  provider: ProviderInfo;
  /** This provider's accounts, most preferred first. */
  accounts: ProviderAccount[];
  /** The vendor's own app on this computer, when the scan found it. */
  externalAgent?: ExternalAgent | null;
  expanded: AccountId | null;
  now?: Date;
  onToggle: (id: AccountId) => void;
  onAdd: () => void;
  onEdit: (account: ProviderAccount) => void;
  onRemove: (account: ProviderAccount) => void;
  onReorder: (updates: PriorityUpdate[]) => void;
  run: RunAction;
}

const GROUP_BADGE = localizeFields({ cloud: "Cloud", aggregator: "Aggregator", local: "Local" }, "providerDashboard.groupBadge", ["cloud", "aggregator", "local"]);

export function ProviderCard({ api, provider, accounts, externalAgent = null, expanded, now, onToggle, onAdd, onEdit, onRemove, onReorder, run }: ProviderCardProps) {
  const t = useT();
  const status = providerStatus(accounts, now);
  const warning = subscriptionBanner(provider);
  const login = provider.vendor_login;
  const another = accounts.length > 0;
  /** Gateway accounts need an adapter; a sign-in through the vendor's app does not. */
  const canAdd = provider.adapter_ready || login?.allowed === true;
  /** This plan is signed in to on the Connect an AI page, not added here with a key. */
  const chatGptPlan = provider.kind === "chat_gpt_plan";
  const [dragFrom, setDragFrom] = useState<number | null>(null);
  const [dragOver, setDragOver] = useState<number | null>(null);

  const cardRef = useRef<HTMLElement>(null);
  /** The Move button pressed last: the reordered list re-renders, and focus must stay on it. */
  const refocus = useRef<string | null>(null);
  useEffect(() => {
    const key = refocus.current;
    if (!key) return;
    refocus.current = null;
    const button = cardRef.current?.querySelector<HTMLElement>(`[data-move="${CSS.escape(key)}"]`);
    if (button && document.activeElement !== button) button.focus();
  }, [accounts]);

  const move = (from: number, to: number, focusKey?: string) => {
    const account = accounts[from];
    if (!account || to < 0 || to >= accounts.length || to === from) return;
    refocus.current = focusKey ?? null;
    onReorder(reorderPriorities(accounts, from, to));
    announce(movedText(account.display_name, to, accounts.length));
  };

  const endDrag = () => {
    setDragFrom(null);
    setDragOver(null);
  };

  const onDrop = (e: DragEvent, index: number) => {
    e.preventDefault();
    if (dragFrom != null && dragFrom !== index) move(dragFrom, index);
    endDrag();
  };

  const headingId = `pd-provider-${provider.kind}`;
  const addReasonId = `pd-add-reason-${provider.kind}`;

  return (
    <article ref={cardRef} className={cx("pd-card", accounts.length > 0 && "pd-card-connected")} aria-labelledby={headingId}>
      <header className="pd-card-head">
        <div className="pd-card-title">
          <h3 id={headingId}>{provider.name}</h3>
          <Badge tone={provider.group === "local" ? "accent" : "neutral"}>{GROUP_BADGE[provider.group]}</Badge>
        </div>
        <div className="pd-card-meta">
          <Status tone={status.tone}>{status.label}</Status>
          <span className="pd-muted">{accountCountLabel(accounts.length)}</span>
          {provider.status_page_url && (
            <a className="pd-link" href={provider.status_page_url} target="_blank" rel="noreferrer noopener">
              {t("providerDashboard.statusPage")}
              <ExternalLink size={11} aria-hidden />
            </a>
          )}
        </div>
      </header>

      {provider.plans_not_to_use && (
        <div className="pd-warning" role="note">
          <AlertTriangle size={14} aria-hidden />
          <p>
            <strong>{t("providerDashboard.doNotUse")}</strong> {plansNotFor(provider)}
          </p>
        </div>
      )}

      {login?.allowed && (
        <p className="pd-login-line">
          <span className="pd-muted">{t("providerDashboard.signInThrough", { app: login.app_name })}</span>{" "}
          {externalAgent ? (
            <Status tone={LOGIN_STATE_TONE[externalAgent.installed ? externalAgent.login : "app_not_installed"]}>{LOGIN_STATE_LABEL[externalAgent.installed ? externalAgent.login : "app_not_installed"]}</Status>
          ) : (
            <span className="pd-faint">{t("providerDashboard.notCheckedShort")}</span>
          )}
        </p>
      )}

      {/* Without documented facts the card says nothing; the connect dialog says they are not documented. */}
      {provider.billing.length > 0 && <BillingFacts claims={provider.billing} compact />}

      {accounts.length > 0 && (
        <ol className="pd-accounts" aria-label={t("providerDashboard.accountsLabel", { name: provider.name })}>
          {accounts.map((account, i) => {
            const health = accountHealth(account, now);
            const open = expanded === account.id;
            return (
              <li
                key={account.id}
                className={cx("pd-account", open && "is-open", dragOver === i && dragFrom !== i && "is-drop-target", dragFrom === i && "is-dragging", !account.enabled && "is-disabled")}
                onDragOver={(e) => {
                  if (dragFrom == null) return;
                  e.preventDefault();
                  setDragOver(i);
                }}
                onDrop={(e) => onDrop(e, i)}
              >
                <div className="pd-account-row">
                  {accounts.length > 1 && (
                    <span
                      className="pd-grip"
                      draggable
                      title={t("providerDashboard.dragHint")}
                      aria-hidden
                      onDragStart={(e) => {
                        e.dataTransfer.effectAllowed = "move";
                        e.dataTransfer.setData("text/plain", account.id);
                        setDragFrom(i);
                      }}
                      onDragEnd={endDrag}
                    >
                      <GripVertical size={14} />
                    </span>
                  )}
                  <span className="pd-position num">
                    <span className="sr-only">{t("providerDashboard.position")} </span>
                    {i + 1}
                  </span>
                  <button type="button" className="pd-account-toggle" aria-expanded={open} aria-controls={`pd-details-${account.id}`} onClick={() => onToggle(account.id)}>
                    {open ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
                    <span className="pd-account-name">{account.display_name}</span>
                  </button>
                  <Badge tone={account.connection === "subscription" ? "accent" : "neutral"}>{CONNECTION_BADGE[account.connection]}</Badge>
                  <Status tone={health.tone}>{health.label}</Status>
                  {accounts.length > 1 && (
                    <span className="pd-order">
                      {/* aria-disabled, not disabled: a button that becomes disabled after a move would drop focus to the page. */}
                      <IconButton icon={ArrowUp} label={t("providerDashboard.moveUp", { name: account.display_name })} size={13} aria-disabled={i === 0 || undefined} data-move={`${account.id}:up`} onClick={() => move(i, i - 1, `${account.id}:up`)} />
                      <IconButton icon={ArrowDown} label={t("providerDashboard.moveDown", { name: account.display_name })} size={13} aria-disabled={i === accounts.length - 1 || undefined} data-move={`${account.id}:down`} onClick={() => move(i, i + 1, `${account.id}:down`)} />
                    </span>
                  )}
                </div>
                {open && (
                  <div id={`pd-details-${account.id}`}>
                    <AccountDetails api={api} provider={provider} account={account} now={now} onEdit={() => onEdit(account)} onRemove={() => onRemove(account)} run={run} />
                  </div>
                )}
              </li>
            );
          })}
        </ol>
      )}

      {(warning || login) && (
        <Disclosure inline title={t("aiProviders.goodToKnow")}>
          <div className="pd-more">
          {warning && (
            <div className="pd-warning" role="note">
              <AlertTriangle size={14} aria-hidden />
              <p>
                <strong>{login?.allowed ? t("providerDashboard.notWithKey") : t("providerDashboard.noSubscriptions")}</strong> {warning}
              </p>
            </div>
          )}
            {login && !login.allowed && (
              <p className="pd-login-line">
                <span className="pd-muted">{t("providerDashboard.signInThrough", { app: login.app_name })}</span> <span className="pd-muted">{notAllowedText(provider)}</span>
              </p>
            )}
          {login?.allowed && externalAgent && (
            <p className="pd-login-line">
              <span className="pd-muted">{t("providerDashboard.subscriptionUsage")}</span> {usageLines(externalAgent.usage, now).join("; ") || t("providerDashboard.usageNotAvailable")}
            </p>
          )}
          </div>
        </Disclosure>
      )}

      <footer className="pd-card-foot">
        {chatGptPlan ? (
          <Link to="/accounts" className="btn btn-secondary btn-sm">
            {t("chatgptSignIn.continue")}
          </Link>
        ) : (
          <Button size="sm" icon={Plus} onClick={onAdd} disabled={!canAdd} aria-label={t(another ? "aiProviders.connectAnotherLabel" : "aiProviders.connectLabel", { name: provider.name })} aria-describedby={canAdd ? undefined : addReasonId}>
            {t(another ? "aiProviders.connectAnother" : "aiProviders.connect")}
          </Button>
        )}
        {!canAdd && !chatGptPlan && <span className="pd-muted" id={addReasonId}>{t("providerDashboard.noAdapter", { name: provider.name })}</span>}
        {accounts.length > 1 && <span className="pd-muted">{t("providerDashboard.orderHint")}</span>}
      </footer>
    </article>
  );
}

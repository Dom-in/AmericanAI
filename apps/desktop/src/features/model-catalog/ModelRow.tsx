/**
 * One model in the catalogue: name, badges, access tier and price at a glance, with the owner's
 * controls (star, use, limits). Sizes, sources and capabilities are one click away in "Details".
 */
import { ExternalLink, Pencil, SlidersHorizontal, Star, Trash2 } from "lucide-react";
import { Disclosure } from "@/components/Disclosure";
import { Badge, IconButton, Switch, cx } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { providerLabel, capabilityChips, entryId, formatTokens, isNew, limitsSummary, priceView, tierView, unavailableLabel } from "./logic";
import { CAPABILITIES, DEFAULT_PRIORITY, type CatalogEntry } from "./types";

export interface ModelRowProps {
  entry: CatalogEntry;
  now: Date;
  /** Account display name, when known. */
  accountName?: string | null;
  companyNames?: Map<string, string>;
  busy?: boolean;
  onFavourite: (entry: CatalogEntry, favourite: boolean) => void;
  onEnabled: (entry: CatalogEntry, enabled: boolean) => void;
  onLimits: (entry: CatalogEntry) => void;
  onEdit: (entry: CatalogEntry) => void;
  onRemove: (entry: CatalogEntry) => void;
}

export function ModelRow({ entry, now, accountName, companyNames, busy, onFavourite, onEnabled, onLimits, onEdit, onRemove }: ModelRowProps) {
  const t = useT();
  const price = priceView(entry.pricing);
  const tier = tierView(entry.access);
  const unavailable = unavailableLabel(entry);
  const chips = capabilityChips(entry, CAPABILITIES);
  const limits = limitsSummary(entry, companyNames);
  const fav = entry.settings.favourite;
  const titleId = `mc-row-${entry.id}`;
  const scopeLabel = entry.account_id ? (accountName ?? t("modelCatalog.oneAccount")) : t("modelCatalog.allAccounts");

  return (
    <article className={cx("mc-row", !entry.settings.enabled && "mc-row-disabled", !entry.available && "mc-row-unavailable")} aria-labelledby={titleId} aria-busy={busy || undefined} data-entry={entryId(entry)}>
      <div className="mc-row-head">
        <button type="button" className={cx("mc-star", fav && "is-on")} aria-pressed={fav} aria-label={t("modelCatalog.favouriteLabel", { name: entry.display_name })} title={t("modelCatalog.favourite")} disabled={busy} onClick={() => onFavourite(entry, !fav)}>
          <Star size={15} aria-hidden fill={fav ? "currentColor" : "none"} />
        </button>
        <div className="mc-row-title">
          <h3 id={titleId}>{entry.display_name}</h3>
          <p className="mc-row-sub">
            <span className="mono selectable">{entry.model_id}</span>
            <span aria-hidden>·</span>
            <span>{providerLabel(entry.provider)}</span>
            <span aria-hidden>·</span>
            <span>{scopeLabel}</span>
          </p>
        </div>
        <div className="mc-glance">
          <Badge tone={tier.tone} title={tier.unverified ? t("modelCatalog.unverifiedHint") : undefined}>
            {tier.label}
          </Badge>
          {tier.caveat && <span className="mc-caveat">{tier.caveat}</span>}
          <span className={cx(!price.known && "mc-unknown")}>{price.known ? `${price.text} ${price.unit}` : price.unit}</span>
        </div>
        <div className="mc-row-badges">
          {isNew(entry, now) && <Badge tone="accent">{t("modelCatalog.newBadge")}</Badge>}
          {unavailable && <Badge tone="warn">{unavailable}</Badge>}
          {entry.origin === "manual" && <Badge>{t("modelCatalog.addedByYou")}</Badge>}
          {entry.local && entry.access.tier !== "local" && <Badge>{t("modelCatalog.onThisComputer")}</Badge>}
        </div>
        <div className="mc-row-controls">
          <Switch checked={entry.settings.enabled} onChange={(v) => onEnabled(entry, v)} label={t("aiModels.useModel", { name: entry.display_name })} compact disabled={busy} />
          <IconButton icon={SlidersHorizontal} label={t("modelCatalog.limitsFor", { name: entry.display_name })} disabled={busy} onClick={() => onLimits(entry)} />
          {entry.origin === "manual" && (
            <>
              <IconButton icon={Pencil} label={t("modelCatalog.editLabel", { name: entry.display_name })} disabled={busy} onClick={() => onEdit(entry)} />
              <IconButton icon={Trash2} label={t("modelCatalog.removeLabel", { name: entry.display_name })} disabled={busy} onClick={() => onRemove(entry)} />
            </>
          )}
        </div>
      </div>

      {(limits || entry.settings.priority !== DEFAULT_PRIORITY) && (
        <p className="mc-limits">
          {limits}
          {limits && entry.settings.priority !== DEFAULT_PRIORITY && " · "}
          {entry.settings.priority !== DEFAULT_PRIORITY && t("modelCatalog.priorityValue", { n: entry.settings.priority })}
        </p>
      )}

      <Disclosure inline title={t("aiModels.details")}>
        {entry.family && <p className="mc-meta">{t("modelCatalog.familyOf", { family: entry.family })}</p>}
        <dl className="mc-facts">
          <div>
            <dt>{t("modelCatalog.context")}</dt>
            <dd className={cx(entry.context_window == null && "mc-unknown")}>{formatTokens(entry.context_window)}</dd>
          </div>
          <div>
            <dt>{t("modelCatalog.maxOutput")}</dt>
            <dd className={cx(entry.max_output_tokens == null && "mc-unknown")}>{formatTokens(entry.max_output_tokens)}</dd>
          </div>
          <div className="mc-fact-wide">
            <dt>{t("modelCatalog.price")} {price.known && <span className="mc-fact-unit">{price.unit}</span>}</dt>
            <dd>
              <span className={cx(!price.known && "mc-unknown")}>{price.text}</span>
              {price.cached && <span className="mc-meta"> · {price.cached}</span>}
              <span className="mc-meta mc-provenance">
                {price.known ? (
                  <>
                    {price.source}
                    {price.checked && <>, {price.checked}</>}
                    {price.sourceUrl && <SourceLink url={price.sourceUrl} />}
                  </>
                ) : (
                  price.unit
                )}
              </span>
              {price.currencyNote && <span className="mc-meta mc-provenance">{price.currencyNote}</span>}
            </dd>
          </div>
          <div className="mc-fact-wide">
            <dt>{t("modelCatalog.access")}</dt>
            <dd>
              <Badge tone={tier.tone} title={tier.unverified ? t("modelCatalog.unverifiedHint") : undefined}>
                {tier.label}
              </Badge>
              {tier.caveat && <span className="mc-caveat">{tier.caveat}</span>}
              {tier.limit && <span className="mc-meta mc-provenance">{tier.limit}</span>}
              {(tier.source || tier.checked) && (
                <span className="mc-meta mc-provenance">
                  {tier.source}
                  {tier.source && tier.checked && ", "}
                  {tier.checked}
                  {tier.sourceUrl && <SourceLink url={tier.sourceUrl} />}
                </span>
              )}
            </dd>
          </div>
        </dl>

        <ul className="mc-caps" aria-label={t("modelCatalog.capabilities")}>
          {chips.map((c) => (
            <li key={c.capability} className={cx("mc-cap", `mc-cap-${c.support}`, c.inferred && "mc-cap-inferred")} title={c.note ? t("modelCatalog.capTitleNote", { label: c.label, value: c.value, note: c.note }) : t("modelCatalog.capTitle", { label: c.label, value: c.value })}>
              <span className="mc-cap-mark" aria-hidden>
                {c.support === "yes" ? "✓" : c.support === "no" ? "✕" : "?"}
              </span>
              <span>{c.label}</span>
              <span className="sr-only">: {c.value}</span>
              {c.note && <span className="mc-cap-note">{c.note}</span>}
            </li>
          ))}
        </ul>
      </Disclosure>
    </article>
  );
}

function SourceLink({ url }: { url: string }) {
  const t = useT();
  return (
    <a className="mc-source-link" href={url} target="_blank" rel="noreferrer noopener" title={url}>
      {t("modelCatalog.source")}
      <ExternalLink size={11} aria-hidden />
    </a>
  );
}

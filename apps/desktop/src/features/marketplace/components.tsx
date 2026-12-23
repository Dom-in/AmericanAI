/**
 * Building blocks shared by every Marketplace tab: cards, the featured row,
 * and the parts of an item's page. Tabs pass real data only;
 * nothing here invents counts, ratings or popularity.
 */
import { ArrowLeft, ExternalLink, type LucideIcon } from "lucide-react";
import { isValidElement, type ReactElement, type ReactNode } from "react";
import { Link } from "react-router";
import { Badge, cx, type Tone } from "@/components/ui";
import { t } from "@/lib/i18n";

/** Where an item comes from, as far as RivoBot can tell. */
export type Provenance = "official" | "community" | "unverified" | "builtin";

const PROVENANCE_TONE: Record<Provenance, Tone> = {
  official: "ok",
  community: "neutral",
  unverified: "warn",
  builtin: "accent",
};

export function ProvenanceBadge({ provenance }: { provenance: Provenance }) {
  return (
    <Badge tone={PROVENANCE_TONE[provenance]} title={t(`marketplace.provenanceHint.${provenance}`)}>
      {t(`marketplace.provenance.${provenance}`)}
    </Badge>
  );
}

/** Who made it and whether that is known, as plain text. Only "unverified" stands out. */
function SourceLine({ publisher, provenance }: { publisher: string; provenance: Provenance }) {
  return (
    <span className="market-source muted">
      {t("marketplace.by", { publisher })} <span aria-hidden>·</span>{" "}
      <span className={cx(provenance === "unverified" && "market-unverified")} title={t(`marketplace.provenanceHint.${provenance}`)}>
        {t(`marketplace.provenance.${provenance}`)}
      </span>
    </span>
  );
}

/** An icon to put in the standard square, or a finished picture (an app's logo, a skill's tile) shown as it is. */
export type ItemArt = LucideIcon | ReactElement;

/** A square with the item's icon, or its initial when it has none. */
export function ItemIcon({ name, icon }: { name: string; icon?: ItemArt }) {
  if (isValidElement(icon)) return icon;
  const Icon = icon as LucideIcon | undefined;
  return (
    <span className="market-icon" aria-hidden>
      {Icon ? <Icon size={18} /> : name.trim().charAt(0).toUpperCase()}
    </span>
  );
}

export interface MarketCardProps {
  to: string;
  name: string;
  publisher: string;
  provenance: Provenance;
  summary: string;
  icon?: ItemArt;
  /** Drawn instead of the icon (an agent's avatar). */
  picture?: ReactNode;
  /** The card's one button (Add, Connect...). Clicks on it do not open the item. */
  action?: ReactNode;
  /** Only what the owner should know before pressing the button (a warning, what it needs). */
  meta?: ReactNode;
}

export function MarketCard({ to, name, publisher, provenance, summary, icon, picture, action, meta }: MarketCardProps) {
  return (
    <article className="market-card" role="listitem">
      <Link to={to} className="market-card-link">
        <div className="market-card-head">
          {picture ?? <ItemIcon name={name} icon={icon} />}
          <div className="market-card-title">
            <h3>{name}</h3>
            <SourceLine publisher={publisher} provenance={provenance} />
          </div>
        </div>
        <p className="market-card-summary" title={summary}>{summary}</p>
      </Link>
      <div className="market-card-foot">
        <div className="market-card-badges">{meta}</div>
        {action && <div className="market-card-action">{action}</div>}
      </div>
    </article>
  );
}

export function CardGrid({ children, label }: { children: ReactNode; label?: string }) {
  return (
    <div className="market-grid" role="list" aria-label={label}>
      {children}
    </div>
  );
}

/** A grid, with a heading when there is more than one. Featured rows are chosen in the tab's data, never by popularity. */
export function MarketSection({ title, children }: { title?: string | null; children: ReactNode }) {
  return (
    <section className="market-section">
      {title && <h2>{title}</h2>}
      {children}
    </section>
  );
}

/** One item's page: a header, sections on the left and an information block on the right. */
export function DetailLayout({ backTo, header, children, aside }: { backTo: string; header: ReactNode; children: ReactNode; aside?: ReactNode }) {
  return (
    <div className="market-detail">
      <Link to={backTo} className="market-back">
        <ArrowLeft size={14} aria-hidden />
        {t("marketplace.back")}
      </Link>
      <header className="market-detail-head">{header}</header>
      <div className="market-detail-body">
        <div className="market-detail-main">{children}</div>
        {aside && <aside className="market-detail-aside">{aside}</aside>}
      </div>
    </div>
  );
}

export function DetailHeader({
  name,
  publisher,
  provenance,
  version,
  versionInWords = false,
  summary,
  icon,
  picture,
  actions,
}: Omit<MarketCardProps, "to" | "action" | "meta"> & {
  /** A version number ("2.7.0") in monospace; omitted when unknown. */
  version?: string | null;
  /** `version` is words in the owner's language ("Hosted service"), not a number: plain text. */
  versionInWords?: boolean;
  actions?: ReactNode;
}) {
  return (
    <>
      {picture ?? <ItemIcon name={name} icon={icon} />}
      <div className="market-detail-title">
        <h1 tabIndex={-1}>{name}</h1>
        <div className="market-card-badges">
          <span className="muted">{t("marketplace.by", { publisher })}</span>
          <ProvenanceBadge provenance={provenance} />
          {version && <span className={versionInWords ? "muted" : "muted mono"}>{version}</span>}
        </div>
        <p className="page-desc">{summary}</p>
      </div>
      {actions && <div className="page-actions">{actions}</div>}
    </>
  );
}

export function DetailSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="market-detail-section">
      <h2>{title}</h2>
      {children}
    </section>
  );
}

export interface InfoRow {
  label: string;
  /** Plain text, or a link when `href` is given. `null` shows "not published". */
  value: string | null;
  href?: string | null;
}

/** The facts about an item: publisher, website, privacy policy, license, source. */
export function InfoBlock({ title, rows }: { title?: string; rows: InfoRow[] }) {
  return (
    <section className="market-info">
      <h2>{title ?? t("marketplace.information")}</h2>
      <dl>
        {rows.map((r) => (
          <div key={r.label} className="market-info-row">
            <dt>{r.label}</dt>
            <dd>
              {r.value === null ? (
                <span className="muted">{t("marketplace.notPublished")}</span>
              ) : r.href ? (
                <a href={r.href} target="_blank" rel="noreferrer noopener" className="selectable">
                  {r.value}
                  <ExternalLink size={11} aria-hidden />
                </a>
              ) : (
                <span className="selectable">{r.value}</span>
              )}
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}

import { Plug } from "lucide-react";
import { Link } from "react-router";
import { Badge, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import type { AppCard, AppsOverview } from "@/lib/api-apps";
import { t, useT } from "@/lib/i18n";
import { CardGrid, MarketCard, MarketSection } from "../components";
import { marketplacePath, type MarketplaceListProps } from "../registry";
import { featuredApps, filterApps, needsSummary, notReady } from "./logic";
import { useApps } from "./links";
import "./apps.css";

export function AppsList({ query, category }: MarketplaceListProps) {
  useT();
  const apps = useApps();
  return <AppsListView data={apps.data} error={apps.error} loading={apps.isPending} onRetry={() => void apps.refetch()} query={query} category={category} />;
}

export interface AppsListViewProps extends MarketplaceListProps {
  data: AppsOverview | undefined;
  error: unknown;
  loading: boolean;
  onRetry?: () => void;
}

export function AppsListView({ data, error, loading, onRetry, query, category }: AppsListViewProps) {
  if (error) return <ErrorState error={error} title={t("marketplaceApps.loadFailed")} onRetry={onRetry} />;
  if (loading || !data) return <Skeleton lines={4} />;
  const all = filterApps(data.apps, query, category);
  // A search keeps one list, so the app that was named stays on top.
  const later = query.trim() ? [] : all.filter(notReady);
  const ready = all.filter((c) => !later.includes(c));
  const featured = featuredApps(data.apps, query, category);
  return (
    <>
      <p className="muted market-note">
        {t("marketplaceApps.intro")} <Link to="/mcp">{t("marketplaceApps.advancedLink")}</Link>
      </p>
      {featured.length > 0 && (
        <MarketSection title={t("marketplaceApps.featured")}>
          <CardGrid label={t("marketplaceApps.featured")}>{featured.map((c) => <AppCardView key={c.app.id} card={c} />)}</CardGrid>
        </MarketSection>
      )}
      {all.length === 0 ? (
        <EmptyState icon={Plug} title={data.apps.length === 0 ? t("marketplaceApps.emptyTitle") : t("marketplaceApps.noMatchTitle")}>
          <p>{data.apps.length === 0 ? t("marketplaceApps.emptyBody") : t("marketplaceApps.noMatchBody")}</p>
        </EmptyState>
      ) : (
        <>
          {ready.length > 0 && (
            <MarketSection title={t("marketplaceApps.allApps")}>
              <CardGrid label={t("marketplaceApps.allApps")}>{ready.map((c) => <AppCardView key={c.app.id} card={c} />)}</CardGrid>
            </MarketSection>
          )}
          {later.length > 0 && (
            <MarketSection title={t("marketplaceApps.notReady")}>
              <p className="muted market-note">{t("marketplaceApps.notReadyBody")}</p>
              <CardGrid label={t("marketplaceApps.notReady")}>{later.map((c) => <AppCardView key={c.app.id} card={c} />)}</CardGrid>
            </MarketSection>
          )}
        </>
      )}
      <p className="muted market-note">{t("marketplaceApps.checked", { date: data.checked })}</p>
    </>
  );
}

function AppCardView({ card }: { card: AppCard }) {
  const { app, connection, support } = card;
  const to = marketplacePath("apps", app.id);
  const action = connection ? (
    <Badge tone={connection.needs_review ? "warn" : "ok"}>{connection.needs_review ? t("marketplaceApps.needsReview") : t("marketplaceApps.connected")}</Badge>
  ) : support === "oauth_not_supported" ? (
    <Badge tone="neutral">{t("marketplaceApps.oauthSoon")}</Badge>
  ) : (
    <Link className="btn btn-secondary btn-sm" to={to}>
      {support === "builtin" ? t("marketplaceApps.setUp") : t("marketplaceApps.connect")}
    </Link>
  );
  return (
    <MarketCard
      to={to}
      name={app.name}
      publisher={app.publisher}
      provenance={app.provenance}
      version={app.version}
      summary={app.summary}
      action={action}
      meta={<span className="muted">{t(`marketplaceApps.needsShort.${needsSummary(app)}`)}</span>}
    />
  );
}

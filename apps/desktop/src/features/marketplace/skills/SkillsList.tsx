/**
 * The Skills tab's list: a Featured row (the AmericanAI Essentials pack and
 * a few built-ins chosen by AmericanAI, never by popularity), then the others
 * by category, then the owner's sources (closed until there is one).
 */
import { useQuery } from "@tanstack/react-query";
import { BookOpen } from "lucide-react";
import { Link } from "react-router";
import { Badge, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { CardGrid, MarketCard, MarketSection } from "../components";
import { localSummary } from "../localized";
import { marketplacePath, type MarketplaceListProps } from "../registry";
import { marketKeys, skillMarketApi, type MarketItem, type Marketplace } from "./api";
import { appCardLink, appName, useAppConnected } from "./appLinks";
import { AddButton, EssentialsButton, useReviewDialog } from "./actions";
import { ESSENTIALS_ID, byCategory, featuredItems, filterItems, isAgentOnly, isOfficialDownload, provenanceOf } from "./logic";
import { EssentialsIcon, SkillIcon } from "./SkillIcon";
import { SourcesPanel } from "./SourcesPanel";
import "./skills.css";

export function useMarketplace() {
  return useQuery({ queryKey: marketKeys.marketplace, queryFn: skillMarketApi.marketplace });
}

export function SkillsList({ query, category }: MarketplaceListProps) {
  const t = useT();
  const market = useMarketplace();
  if (market.error) return <ErrorState error={market.error} title={t("marketplaceSkills.loadFailed")} onRetry={() => void market.refetch()} />;
  if (!market.data) return <Skeleton lines={6} />;
  return <SkillsListView market={market.data} query={query} category={category} />;
}

/** For the shell's search: how many skills match, or `null` until they are loaded. */
export function useSkillMatches(query: string): number | null {
  const market = useMarketplace();
  return market.data ? filterItems(market.data.items, query, null).length : null;
}

/** The list without loading: what the tests render. */
export function SkillsListView({ market, query, category }: { market: Marketplace } & MarketplaceListProps) {
  const t = useT();
  const review = useReviewDialog();
  const items = filterItems(market.items, query, category);
  const filtering = query.trim() !== "" || category !== null;
  const featured = filtering ? [] : featuredItems(market.items);
  const rest = byCategory(items.filter((i) => !featured.includes(i))).flatMap((g) => g.items);
  const hasEssentials = market.essentials.skills.length > 0;
  return (
    <>
      {!filtering && (hasEssentials || featured.length > 0) && (
        <MarketSection title={t("marketplaceSkills.featured")}>
          <CardGrid label={t("marketplaceSkills.featured")}>
            {hasEssentials && (
              <MarketCard
                to={marketplacePath("skills", ESSENTIALS_ID)}
                name={t("marketplaceSkills.essentialsName")}
                publisher="AmericanAI"
                provenance="official"
                summary={t("marketplaceSkills.essentialsSummary", { count: market.essentials.skills.length })}
                icon={<EssentialsIcon />}
                meta={<span className="muted">{t("marketplaceSkills.essentialsAdded", { added: market.essentials.added, total: market.essentials.skills.length })}</span>}
                action={<EssentialsButton essentials={market.essentials} />}
              />
            )}
            {featured.map((i) => (
              <SkillCard key={i.key} item={i} onReview={review.open} onAddTo={review.addTo} />
            ))}
          </CardGrid>
        </MarketSection>
      )}
      {market.items.filter((i) => !isAgentOnly(i)).length === 0 ? (
        <EmptyState icon={BookOpen} title={t("marketplaceSkills.emptyTitle")}>
          <p>{t("marketplaceSkills.emptyBody")}</p>
        </EmptyState>
      ) : items.length === 0 ? (
        <EmptyState icon={BookOpen} title={t("marketplaceSkills.noMatchTitle")} compact>
          <p>{t("marketplaceSkills.noMatchBody")}</p>
        </EmptyState>
      ) : (
        rest.length > 0 && (
          <MarketSection title={filtering ? null : t("marketplaceSkills.more")}>
            <CardGrid label={t("marketplaceSkills.tab")}>
              {rest.map((i) => (
                <SkillCard key={i.key} item={i} onReview={review.open} onAddTo={review.addTo} />
              ))}
            </CardGrid>
          </MarketSection>
        )
      )}
      <details className="skill-sources-box" open={market.sources.length > 0 || undefined}>
        <summary>{t("marketplaceSkills.sourcesOpen")}</summary>
        <SourcesPanel sources={market.sources} />
      </details>
      {review.dialog}
    </>
  );
}

export function SkillCard({ item, onReview, onAddTo }: { item: MarketItem; onReview: (packageId: string, version: string) => void; onAddTo: (item: MarketItem) => void }) {
  const t = useT();
  return (
    <MarketCard
      to={marketplacePath("skills", item.key)}
      name={item.name}
      publisher={item.publisher || t("marketplaceSkills.unknownPublisher")}
      provenance={provenanceOf(item)}
      summary={localSummary(item)}
      icon={<SkillIcon item={item} />}
      meta={<CardNotes item={item} />}
      action={<AddButton quiet item={item} onReview={onReview} onAddTo={onAddTo} />}
    />
  );
}

function CardNotes({ item }: { item: MarketItem }) {
  const t = useT();
  const isAppConnected = useAppConnected();
  return (
    <>
      {item.impersonation && (
        <Badge tone="danger" title={t("marketplaceSkills.impersonationHint")}>
          {t("marketplaceSkills.impersonation")}
        </Badge>
      )}
      {isOfficialDownload(item) && item.state.state === "added" && <Badge tone="ok">{t("officialSkills.downloaded")}</Badge>}
      {item.update && <Badge tone="warn">{t("marketplaceSkills.updateBadge", { version: item.update.version })}</Badge>}
      {item.requires_apps
        .filter((a) => !isAppConnected(a))
        .map((a) => (
          <Link key={a} className="skill-needs" to={appCardLink(a)}>
            {t("marketplaceSkills.needsApp", { app: appName(a) })}
          </Link>
        ))}
    </>
  );
}

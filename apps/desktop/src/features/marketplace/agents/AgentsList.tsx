/**
 * The Agents tab's list: a Featured row (official agents chosen by
 * AmericanAI, never by popularity), then a section per category. Official
 * agents are the job profiles built into the app; agent packages come from
 * the owner's skill sources and go through the same review as skills.
 */
import { useQuery } from "@tanstack/react-query";
import { Bot } from "lucide-react";
import { useState } from "react";
import { Badge, Button, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { TIER_LABEL } from "@/features/hire-from-profile/logic";
import type { MinTier } from "@/features/hire-from-profile/types";
import { useT } from "@/lib/i18n";
import { CardGrid, MarketCard, MarketSection } from "../components";
import { marketplacePath, type MarketplaceListProps } from "../registry";
import { AddButton, useReviewDialog } from "../skills/actions";
import { agentKeys, agentMarketApi, type AgentMarketplace } from "./api";
import { AddToCompanyDialog, type AddTarget } from "./AddToCompanyDialog";
import { AGENT_ICON } from "./icons";
import { byCategory, entries, featuredEntries, filterEntries, provenanceOfEntry, type AgentEntry } from "./logic";
import "./agents.css";

export function useAgentMarketplace() {
  return useQuery({ queryKey: agentKeys.marketplace, queryFn: agentMarketApi.marketplace });
}

export function AgentsList({ query, category }: MarketplaceListProps) {
  const t = useT();
  const market = useAgentMarketplace();
  if (market.error) return <ErrorState error={market.error} title={t("marketplaceAgents.loadFailed")} onRetry={() => void market.refetch()} />;
  if (!market.data) return <Skeleton lines={6} />;
  return <AgentsListView market={market.data} query={query} category={category} />;
}

/** The list without loading: what the tests render. */
export function AgentsListView({ market, query, category }: { market: AgentMarketplace } & MarketplaceListProps) {
  const t = useT();
  const review = useReviewDialog();
  const [adding, setAdding] = useState<AddTarget | null>(null);
  const all = entries(market);
  const shown = filterEntries(all, query, category);
  const filtering = query.trim() !== "" || category !== null;
  const featured = featuredEntries(all);
  const card = (e: AgentEntry, prefix = "") => <AgentCard key={`${prefix}${e.key}`} entry={e} onReview={review.open} onAdd={setAdding} />;
  return (
    <>
      <p className="muted agent-intro">{t("marketplaceAgents.intro")}</p>
      {!filtering && featured.length > 0 && (
        <MarketSection title={t("marketplaceAgents.featured")}>
          <CardGrid label={t("marketplaceAgents.featured")}>{featured.map((e) => card(e, "featured-"))}</CardGrid>
        </MarketSection>
      )}
      {all.length === 0 ? (
        <EmptyState icon={Bot} title={t("marketplaceAgents.emptyTitle")}>
          <p>{t("marketplaceAgents.emptyBody")}</p>
        </EmptyState>
      ) : shown.length === 0 ? (
        <EmptyState icon={Bot} title={t("marketplaceAgents.noMatchTitle")} compact>
          <p>{t("marketplaceAgents.noMatchBody")}</p>
        </EmptyState>
      ) : (
        byCategory(shown).map((g) => (
          <MarketSection key={g.category} title={t(`marketplaceAgents.category.${g.category}`)}>
            <CardGrid label={t(`marketplaceAgents.category.${g.category}`)}>{g.entries.map((e) => card(e))}</CardGrid>
          </MarketSection>
        ))
      )}
      {all.every((e) => e.kind === "builtin") && <p className="muted agent-intro">{t("marketplaceAgents.packagesHint")}</p>}
      {adding && <AddToCompanyDialog target={adding} onClose={() => setAdding(null)} />}
      {review.dialog}
    </>
  );
}

export function AgentCard({ entry, onReview, onAdd }: { entry: AgentEntry; onReview: (packageId: string, version: string) => void; onAdd: (target: AddTarget) => void }) {
  const t = useT();
  const icon = AGENT_ICON[entry.category] ?? Bot;
  if (entry.kind === "builtin") {
    const a = entry.agent;
    return (
      <MarketCard
        to={marketplacePath("agents", entry.key)}
        name={entry.name}
        publisher="AmericanAI"
        provenance="official"
        summary={entry.summary}
        icon={icon}
        meta={<ClassBadge tier={a.profile.spec.min_tier} />}
        action={
          <Button size="sm" variant={a.added_to.length > 0 ? "secondary" : "primary"} onClick={() => onAdd({ key: a.key, name: entry.name, profileId: a.key, addedTo: a.added_to, withheld: [] })} aria-label={t("marketplaceAgents.addToCompanyLabel", { name: entry.name })}>
            {a.added_to.length > 0 ? t("marketplaceAgents.inCompanies", { count: a.added_to.length }) : t("marketplaceAgents.addToCompany")}
          </Button>
        }
      />
    );
  }
  const m = entry.pkg.market;
  return (
    <MarketCard
      to={marketplacePath("agents", entry.key)}
      name={entry.name}
      publisher={m.publisher || t("marketplaceAgents.unknownPublisher")}
      provenance={provenanceOfEntry(entry)}
      version={m.version}
      summary={entry.summary}
      icon={icon}
      meta={
        <>
          {m.impersonation && (
            <Badge tone="danger" title={t("marketplaceAgents.impersonationHint")}>
              {t("marketplaceAgents.impersonation")}
            </Badge>
          )}
          {m.update && <Badge tone="warn">{t("marketplaceAgents.updateBadge", { version: m.update.version })}</Badge>}
        </>
      }
      action={<AddButton item={m} onReview={onReview} />}
    />
  );
}

/** The recommended model class: a tier, never a model. */
export function ClassBadge({ tier }: { tier: MinTier }) {
  const t = useT();
  return <Badge tone="neutral">{t("marketplaceAgents.classBadge", { tier: TIER_LABEL[tier] })}</Badge>;
}

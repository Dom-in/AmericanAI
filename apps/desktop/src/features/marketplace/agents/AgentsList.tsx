/**
 * The Agents tab's list: a Featured row (official agents chosen by
 * AmericanAI, never by popularity), then the others by category. Official
 * agents are the job profiles built into the app; agent packages come from
 * the owner's skill sources and go through the same review as skills.
 */
import { useQuery } from "@tanstack/react-query";
import { Bot } from "lucide-react";
import { useState } from "react";
import { EmployeeAvatar } from "@/components/avatar";
import { Badge, Button, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { CardGrid, MarketCard, MarketSection } from "../components";
import { marketplacePath, type MarketplaceListProps } from "../registry";
import { AddButton, useReviewDialog } from "../skills/actions";
import { agentKeys, agentMarketApi, type AgentMarketplace } from "./api";
import { AddToCompanyDialog, type AddTarget } from "./AddToCompanyDialog";
import { ShareEmployeeDialog } from "./ShareEmployeeDialog";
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

/** For the shell's search: how many agents match, or `null` until they are loaded. */
export function useAgentMatches(query: string): number | null {
  const market = useAgentMarketplace();
  return market.data ? filterEntries(entries(market.data), query, null).length : null;
}

/** The list without loading: what the tests render. */
export function AgentsListView({ market, query, category }: { market: AgentMarketplace } & MarketplaceListProps) {
  const t = useT();
  const review = useReviewDialog();
  const [adding, setAdding] = useState<AddTarget | null>(null);
  const [sharing, setSharing] = useState(false);
  const all = entries(market);
  const shown = filterEntries(all, query, category);
  const filtering = query.trim() !== "" || category !== null;
  const featured = filtering ? [] : featuredEntries(all);
  const rest = byCategory(shown.filter((e) => !featured.includes(e))).flatMap((g) => g.entries);
  const card = (e: AgentEntry) => <AgentCard key={e.key} entry={e} onReview={review.open} onAdd={setAdding} />;
  return (
    <>
      {featured.length > 0 && (
        <MarketSection title={t("marketplaceAgents.featured")}>
          <CardGrid label={t("marketplaceAgents.featured")}>{featured.map(card)}</CardGrid>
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
        rest.length > 0 && (
          <MarketSection title={featured.length > 0 ? t("marketplaceAgents.more") : null}>
            <CardGrid label={t("marketplaceAgents.tab")}>{rest.map(card)}</CardGrid>
          </MarketSection>
        )
      )}
      {!filtering && all.every((e) => e.kind === "builtin") && <p className="muted agent-intro">{t("marketplaceAgents.packagesHint")}</p>}
      {!filtering && (
        <Button size="sm" variant="ghost" onClick={() => setSharing(true)}>
          {t("marketplaceAgents.share.open")}
        </Button>
      )}
      {sharing && <ShareEmployeeDialog onClose={() => setSharing(false)} />}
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
        picture={<EmployeeAvatar id={entry.key} name={entry.name} size="row" decorative />}
        action={
          <Button size="sm" onClick={() => onAdd({ key: a.key, name: entry.name, addedTo: a.added_to, withheld: [] })} aria-label={t("marketplaceAgents.addToCompanyLabel", { name: entry.name })}>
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
      action={<AddButton quiet item={m} onReview={onReview} />}
    />
  );
}

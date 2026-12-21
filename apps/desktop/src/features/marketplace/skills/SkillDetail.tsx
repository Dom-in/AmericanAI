/**
 * One skill's page: what it does, what it never does, the apps it needs, the
 * permissions and hosts it declares, where it comes from and who stands
 * behind it. An update that asks for more shows exactly what is new, and
 * goes through review and approval again.
 */
import { useMutation } from "@tanstack/react-query";
import { BookOpen } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Skeleton } from "@/components/ui";
import { formatDateTime } from "@/lib/format";
import { permissionItems } from "@/lib/extensions";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { DetailHeader, DetailLayout, DetailSection, InfoBlock, type InfoRow } from "../components";
import { detailsAreForeign, localSummary } from "../localized";
import { marketplacePath, type MarketplaceDetailProps } from "../registry";
import { skillMarketApi, type MarketItem, type Marketplace, type TrustState } from "./api";
import { appCardLink, appName, useAppConnected } from "./appLinks";
import { AddButton, EssentialsButton, useRefreshSkills, useReviewDialog } from "./actions";
import { ESSENTIALS_ID, essentialsItems, findItem, isEmptyPermissions, isOfficialDownload, provenanceOf, widens } from "./logic";
import { EssentialsIcon, SkillIcon } from "./SkillIcon";
import { useMarketplace } from "./SkillsList";
import { WhoHasIt } from "./WhoHasIt";
import "./skills.css";

export function SkillDetail({ itemId }: MarketplaceDetailProps) {
  const t = useT();
  const market = useMarketplace();
  if (market.error) return <ErrorState error={market.error} title={t("marketplaceSkills.loadFailed")} onRetry={() => void market.refetch()} />;
  if (!market.data) return <Skeleton lines={8} />;
  return <SkillDetailView market={market.data} itemId={itemId} />;
}

export function SkillDetailView({ market, itemId }: { market: Marketplace; itemId: string }) {
  const t = useT();
  const back = marketplacePath("skills");
  if (itemId === ESSENTIALS_ID) return <EssentialsDetail market={market} />;
  const item = findItem(market, itemId);
  if (!item) {
    return (
      <EmptyState icon={BookOpen} title={t("marketplaceSkills.notFoundTitle")}>
        <p>{t("marketplaceSkills.notFoundBody")}</p>
        <Link to={back}>{t("marketplace.back")}</Link>
      </EmptyState>
    );
  }
  return <ItemDetail item={item} />;
}

function ItemDetail({ item }: { item: MarketItem }) {
  const t = useT();
  const isAppConnected = useAppConnected();
  const review = useReviewDialog();
  const refresh = useRefreshSkills();
  const remove = useMutation({
    mutationFn: () => skillMarketApi.removeBuiltin(item.skill ?? ""),
    onSuccess: () => {
      refresh();
      toast("success", t("marketplaceSkills.removed", { name: item.name }));
    },
    onError: (err) => toast("error", t("marketplaceSkills.notRemoved", { name: item.name }), err.message),
  });
  const builtIn = item.origin.kind === "built_in";
  const download = isOfficialDownload(item);
  const downloaded = download && item.state.state === "added";
  const perms = item.permissions ? permissionItems(item.permissions) : null;
  const rows: InfoRow[] = [
    { label: t("marketplaceSkills.info.publisher"), value: item.publisher || null },
    { label: t("marketplaceSkills.info.trust"), value: download ? t("officialSkills.trust") : trustText(item.trust, t) },
    { label: t("marketplaceSkills.info.version"), value: item.version },
    { label: t("marketplaceSkills.info.updated"), value: item.updated ? formatUpdated(item.updated) : null },
    {
      label: t("marketplaceSkills.info.source"),
      value: item.origin.kind === "built_in" ? t("marketplaceSkills.builtInSource") : item.origin.kind === "official" ? t("officialSkills.source") : `${item.origin.name} (${item.origin.location})`,
      href: item.origin.kind === "official" ? item.origin.url : null,
    },
    { label: t("marketplaceSkills.info.package"), value: item.package_id },
  ];
  return (
    <DetailLayout
      backTo={marketplacePath("skills")}
      header={
        <DetailHeader
          name={item.name}
          publisher={item.publisher || t("marketplaceSkills.unknownPublisher")}
          provenance={provenanceOf(item)}
          version={item.version}
          summary={localSummary(item)}
          icon={<SkillIcon item={item} />}
          actions={
            <>
              <AddButton item={item} onReview={review.open} onShowReview={review.show} onAddTo={review.addTo} />
              {builtIn && item.state.state === "added" && (
                <Button size="sm" busy={remove.isPending} onClick={() => remove.mutate()}>
                  {t("marketplaceSkills.remove")}
                </Button>
              )}
              {downloaded && <Badge tone="ok">{t("officialSkills.downloaded")}</Badge>}
              {downloaded && <RemoveDownload item={item} />}
            </>
          }
        />
      }
      aside={<InfoBlock rows={rows} />}
    >
      {item.impersonation && (
        <DetailSection title={t("marketplaceSkills.impersonation")}>
          <p className="skill-warning">{t("marketplaceSkills.impersonationHint")}</p>
        </DetailSection>
      )}
      <DetailSection title={t("marketplaceSkills.about")}>
        {item.summaries && detailsAreForeign() && <p className="muted">{t("marketplace.detailsInEnglish")}</p>}
        <p className="selectable">{item.description}</p>
        {!builtIn && !download && <p className="muted">{t("marketplaceSkills.claimNote")}</p>}
        {download && item.state.state === "available" && <p className="muted">{t("officialSkills.howItWorks")}</p>}
      </DetailSection>
      {downloaded && <WhoHasIt item={item} />}
      <DetailSection title={t("marketplaceSkills.never")}>
        {item.never ? <p className="selectable">{item.never}</p> : <p className="muted">{t("marketplaceSkills.neverMissing")}</p>}
      </DetailSection>
      <DetailSection title={t("marketplaceSkills.apps")}>
        {item.requires_apps.length === 0 ? (
          <p className="muted">{t("marketplaceSkills.noApps")}</p>
        ) : (
          <ul className="skill-list">
            {item.requires_apps.map((a) => (
              <li key={a}>
                <Link to={appCardLink(a)}>{appName(a)}</Link>{" "}
                <Badge tone={isAppConnected(a) ? "ok" : "warn"}>{isAppConnected(a) ? t("marketplaceSkills.appConnected") : t("marketplaceSkills.appNotConnected")}</Badge>
              </li>
            ))}
          </ul>
        )}
      </DetailSection>
      <DetailSection title={t("marketplaceSkills.permissions")}>
        {perms === null ? (
          <p className="muted">{t("marketplaceSkills.permissionsUnknown")}</p>
        ) : perms.length === 0 ? (
          <p className="muted">{t("marketplaceSkills.permissionsNone")}</p>
        ) : (
          <ul className="skill-list">
            {perms.map((p) => (
              <li key={p.key}>{p.label}</li>
            ))}
          </ul>
        )}
        <h3 className="skill-subhead">{t(download ? "officialSkills.hosts" : "marketplaceSkills.hosts")}</h3>
        {download && item.network_hosts.length > 0 && <p className="muted">{t("officialSkills.hostsNote")}</p>}
        {item.network_hosts.length === 0 ? (
          <p className="muted">{t("marketplaceSkills.hostsNone")}</p>
        ) : (
          <ul className="skill-list mono">
            {item.network_hosts.map((h) => (
              <li key={h}>{h}</li>
            ))}
          </ul>
        )}
      </DetailSection>
      {item.skills.length > 1 && (
        <DetailSection title={t("marketplaceSkills.contains")}>
          <ul className="skill-list mono">
            {item.skills.map((s) => (
              <li key={s}>{s}</li>
            ))}
          </ul>
        </DetailSection>
      )}
      {(item.update || item.pending_diff) && <UpdateSection item={item} onReview={review.open} />}
      {review.dialog}
    </DetailLayout>
  );
}

/** Delete the download, after saying that everybody loses it. */
function RemoveDownload({ item }: { item: MarketItem }) {
  const t = useT();
  const refresh = useRefreshSkills();
  const [asking, setAsking] = useState(false);
  const remove = useMutation({
    mutationFn: () => skillMarketApi.removeOfficial(item.skill ?? ""),
    onSuccess: () => toast("success", t("officialSkills.removed", { name: item.name })),
    onError: (err) => toast("error", t("officialSkills.notRemoved", { name: item.name }), err.message),
    onSettled: () => {
      setAsking(false);
      refresh();
    },
  });
  return (
    <>
      <Button size="sm" onClick={() => setAsking(true)}>
        {t("officialSkills.remove")}
      </Button>
      <ConfirmDialog open={asking} onClose={() => setAsking(false)} onConfirm={() => remove.mutate()} title={t("officialSkills.removeTitle", { name: item.name })} confirmLabel={t("officialSkills.remove")} danger busy={remove.isPending}>
        <p>{t("officialSkills.removeBody")}</p>
      </ConfirmDialog>
    </>
  );
}

function UpdateSection({ item, onReview }: { item: MarketItem; onReview: (packageId: string, version: string) => void }) {
  const t = useT();
  const u = item.update;
  const d = item.pending_diff;
  const newPerms = [...(u?.permissions_added && !isEmptyPermissions(u.permissions_added) ? permissionItems(u.permissions_added) : []), ...(d && !isEmptyPermissions(d.permissions_added) ? permissionItems(d.permissions_added) : [])];
  const newHosts = [...new Set(u?.hosts_added ?? [])];
  return (
    <DetailSection title={t("marketplaceSkills.update", { version: u?.version ?? d?.to_version ?? "" })}>
      {widens(item) ? (
        <>
          <p className="skill-warning">{t("marketplaceSkills.updateWidens")}</p>
          <ul className="skill-list">
            {[...new Map(newPerms.map((p) => [p.key, p])).values()].map((p) => (
              <li key={p.key}>{p.label}</li>
            ))}
            {newHosts.map((h) => (
              <li key={`host-${h}`} className="mono">
                {t("marketplaceSkills.newHost", { host: h })}
              </li>
            ))}
          </ul>
        </>
      ) : (
        <p className="muted">{u?.permissions_added === null && !d ? t("marketplaceSkills.updateUnknown") : t("marketplaceSkills.updateSame")}</p>
      )}
      {d && <p className="muted selectable">{d.summary}</p>}
      {item.state.state === "in_review" && (
        <Button size="sm" onClick={() => onReview(item.package_id, (item.state as { version: string }).version)}>
          {t("marketplaceSkills.openReview")}
        </Button>
      )}
    </DetailSection>
  );
}

function EssentialsDetail({ market }: { market: Marketplace }) {
  const t = useT();
  const items = essentialsItems(market);
  return (
    <DetailLayout
      backTo={marketplacePath("skills")}
      header={
        <DetailHeader
          name={t("marketplaceSkills.essentialsName")}
          publisher="AmericanAI"
          provenance="official"
          version={market.essentials.version}
          summary={t("marketplaceSkills.essentialsSummary", { count: items.length })}
          icon={<EssentialsIcon />}
          actions={<EssentialsButton essentials={market.essentials} />}
        />
      }
      aside={
        <InfoBlock
          rows={[
            { label: t("marketplaceSkills.info.publisher"), value: "AmericanAI" },
            { label: t("marketplaceSkills.info.trust"), value: t("marketplaceSkills.trust.official") },
            { label: t("marketplaceSkills.info.package"), value: market.essentials.package_id },
          ]}
        />
      }
    >
      <DetailSection title={t("marketplaceSkills.essentialsHow")}>
        <p>{t("marketplaceSkills.essentialsHowBody")}</p>
      </DetailSection>
      <DetailSection title={t("marketplaceSkills.contains")}>
        <ul className="skill-list">
          {items.map((i) => (
            <li key={i.key}>
              <Link to={marketplacePath("skills", i.key)}>{i.name}</Link> <span className="muted">{localSummary(i)}</span>{" "}
              {i.state.state === "added" && <Badge tone="ok">{t("marketplaceSkills.addedShort")}</Badge>}
            </li>
          ))}
        </ul>
      </DetailSection>
    </DetailLayout>
  );
}

function trustText(trust: TrustState, t: ReturnType<typeof useT>): string {
  switch (trust.state) {
    case "trusted":
      return t("marketplaceSkills.trust.trusted", { publisher: trust.publisher });
    case "invalid":
      return t("marketplaceSkills.trust.invalid", { reason: trust.reason });
    default:
      return t(`marketplaceSkills.trust.${trust.state}`);
  }
}

/** Built-ins carry a timestamp; listings carry whatever text the index gave. */
function formatUpdated(value: string): string {
  return /^\d{4}-\d{2}-\d{2}T/.test(value) ? formatDateTime(value) : value;
}

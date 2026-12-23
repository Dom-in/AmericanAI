import { useState } from "react";
import { Link } from "react-router";
import { Badge, Button, ErrorState, Skeleton } from "@/components/ui";
import type { AppCard } from "@/lib/api-apps";
import { t, useT } from "@/lib/i18n";
import { UPDATES_APP_ID } from "../../update-posts/model";
import { UpdatesAppDetail } from "../../update-posts/UpdatesAppDetail";
import { DetailHeader, DetailLayout, DetailSection, InfoBlock, type InfoRow } from "../components";
import { detailsAreForeign, localSummary } from "../localized";
import { marketplacePath, type MarketplaceDetailProps } from "../registry";
import { AppLogo } from "./AppLogo";
import { ConnectDialog } from "./ConnectDialog";
import { ConnectionPanel } from "./ConnectionPanel";
import { DiscordBotPanel } from "./DiscordBotPanel";
import { FORGEJO_APP } from "../../forgejo-account/logic";
import { ForgejoPanel } from "../../forgejo-account/ForgejoPanel";
import { GITHUB_APP, GitHubPanel } from "./GitHubPanel";
import { useApps } from "./links";
import "./apps.css";
import { ACCESS_TONE, appLicence, appVersion, capabilitiesByAccess, commandLine, runtimeOf } from "./logic";

/** Set up on its own page here, not in Settings. */
const DISCORD_BOT = "discord-bot";

export function AppDetail({ itemId }: MarketplaceDetailProps) {
  useT();
  const apps = useApps();
  const [connecting, setConnecting] = useState(false);
  const back = marketplacePath("apps");
  if (apps.error) return <ErrorState error={apps.error} title={t("marketplaceApps.loadFailed")} onRetry={() => void apps.refetch()} />;
  if (!apps.data) return <Skeleton lines={6} />;
  const card = apps.data.apps.find((c) => c.app.id === itemId);
  if (!card) return <ErrorState error={new Error(t("marketplaceApps.notInList", { id: itemId }))} title={t("marketplaceApps.notFound")} />;
  // Not a set of tools for employees: it has a page of its own.
  if (card.app.id === UPDATES_APP_ID) return <UpdatesAppDetail app={card.app} backTo={back} />;
  return (
    <>
      <AppDetailView card={card} backTo={back} onConnect={() => setConnecting(true)} />
      <ConnectDialog app={connecting ? card.app : null} onClose={() => setConnecting(false)} />
    </>
  );
}

export function AppDetailView({ card, backTo, onConnect }: { card: AppCard; backTo: string; onConnect: () => void }) {
  const { app, support, connection } = card;
  const caps = capabilitiesByAccess(app);
  const command = commandLine(app);
  const runtime = runtimeOf(app);
  const github = app.id === GITHUB_APP;
  const forgejo = app.id === FORGEJO_APP;
  const setUpHere = app.id === DISCORD_BOT || github || forgejo;
  const actions =
    github || forgejo ? (
      card.signed_in && <Badge tone="ok">{t("marketplaceApps.connected")}</Badge>
    ) : setUpHere ? null : connection ? (
      <Badge tone="ok">{t("marketplaceApps.connected")}</Badge>
    ) : support === "supported" ? (
      <Button variant="primary" onClick={onConnect}>
        {t("marketplaceApps.connect")}
      </Button>
    ) : support === "builtin" && app.connect.kind === "builtin" ? (
      <Link className="btn btn-primary" to={app.connect.settings_path}>
        {t("marketplaceApps.openSettings")}
      </Link>
    ) : (
      <Badge tone="neutral">{t("marketplaceApps.oauthSoon")}</Badge>
    );
  const version = appVersion(app.version);
  const licence = appLicence(app.license);
  // The licence (when written in words) and the price come from the catalogue in English.
  const foreign = detailsAreForeign();
  const info: InfoRow[] = [
    { label: t("marketplaceApps.infoPublisher"), value: app.publisher },
    { label: t("marketplaceApps.infoWebsite"), value: app.website, href: app.website },
    { label: t("marketplaceApps.infoPrivacy"), value: app.privacy_url, href: app.privacy_url },
    { label: t("marketplaceApps.infoLicense"), value: licence.text },
    { label: t("marketplaceApps.infoSource"), value: app.source_url, href: app.source_url },
    { label: t("marketplaceApps.infoDocs"), value: app.docs_url, href: app.docs_url },
    { label: t("marketplaceApps.infoConnects"), value: app.connect.kind === "remote" ? app.connect.url : command ?? t("marketplaceApps.connectsBuiltin") },
  ];
  return (
    <DetailLayout
      backTo={backTo}
      header={<DetailHeader name={app.name} publisher={app.publisher} provenance={app.provenance} version={version?.text ?? null} versionInWords={version ? !version.mono : false} summary={localSummary(app)} icon={<AppLogo id={app.id} name={app.name} category={app.category} />} actions={actions} />}
      aside={
        <>
          <InfoBlock rows={info} />
          {foreign && licence.english && <p className="muted market-note">{t("marketplaceApps.licenceInEnglish")}</p>}
          <p className="muted market-note app-trademarks">{t("marketplaceApps.trademarks")}</p>
        </>
      }
    >
      {github ? <GitHubPanel card={card} /> : forgejo ? <ForgejoPanel /> : setUpHere && <DiscordBotPanel />}
      {connection && !github && <ConnectionPanel app={app} connection={connection} />}
      <DetailSection title={t("marketplaceApps.whatItDoes")}>
        {foreign && <p className="muted">{t("marketplace.detailsInEnglish")}</p>}
        <p>{app.description}</p>
      </DetailSection>
      {/* Its panel above already guides through all of this. */}
      {!setUpHere && (
        <>
          <DetailSection title={t("marketplaceApps.whatAgentsCanDo")}>
            {(["read", "write", "destructive"] as const)
              .filter((a) => caps[a].length > 0)
              .map((a) => (
                <div key={a} className="market-cap-group">
                  <Badge tone={ACCESS_TONE[a]}>{t(`marketplaceApps.access.${a}`)}</Badge>
                  <ul className="plain-list">
                    {caps[a].map((g) => (
                      <li key={g}>{g}</li>
                    ))}
                  </ul>
                </div>
              ))}
            <p className="muted">{t("marketplaceApps.capabilitiesNote")}</p>
          </DetailSection>
          <DetailSection title={t("marketplaceApps.howToConnect")}>
            <ol className="market-steps">
              {support === "oauth_not_supported" && <li>{t("marketplaceApps.stepOauth")}</li>}
              {support === "builtin" && <li>{t("marketplaceApps.stepBuiltin")}</li>}
              {support === "supported" && (
                <>
                  {runtime && <li>{t(`marketplaceApps.stepRuntime.${runtime}`)}</li>}
                  {app.needs.length > 0 && <li>{t("marketplaceApps.stepGetCredentials")}</li>}
                  <li>{t("marketplaceApps.stepConnect")}</li>
                  {command && <li>{t("marketplaceApps.stepApproveCommand", { command })}</li>}
                  <li>{t("marketplaceApps.stepTest")}</li>
                  <li>{t("marketplaceApps.stepReview")}</li>
                  <li>{t("marketplaceApps.stepGrant")}</li>
                </>
              )}
            </ol>
          </DetailSection>
          <DetailSection title={t("marketplaceApps.whatItNeeds")}>
            {app.needs.length === 0 ? (
              <p>{t("marketplaceApps.needsNothing")}</p>
            ) : (
              <ul className="plain-list">
                {app.needs.map((n) => (
                  <li key={n.id}>
                    <strong>{n.label}</strong> <span className="muted">({t(`marketplaceApps.needKind.${n.kind}`)})</span>
                    {n.hint && <span className="muted"> {n.hint}</span>}
                    {n.help_url && (
                      <>
                        {" "}
                        <a href={n.help_url} target="_blank" rel="noreferrer noopener">
                          {t("marketplaceApps.whereToGetIt")}
                        </a>
                      </>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </DetailSection>
        </>
      )}
      {app.example_prompts.length > 0 && (
        <DetailSection title={t("marketplaceApps.examplePrompts")}>
          <ul className="plain-list">
            {app.example_prompts.map((p) => (
              <li key={p} className="selectable">
                {p}
              </li>
            ))}
          </ul>
        </DetailSection>
      )}
      <DetailSection title={t("marketplaceApps.price")}>
        {foreign && <p className="muted">{t("marketplace.detailsInEnglish")}</p>}
        <p>{app.price_note}</p>
        {!setUpHere && <p className="muted">{app.subscription_note ?? t("marketplaceApps.subscriptionGeneric")}</p>}
      </DetailSection>
    </DetailLayout>
  );
}

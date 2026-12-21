/**
 * One agent's page. An official agent shows its job profile; an agent
 * package shows who publishes it, what it requests and what the owner
 * granted in review, then each agent in it once it is installed.
 *
 * The recommended model is a class (minimum tier), never a model: the page
 * lists which of the user's own connected models fit it, through the same
 * staffing rules a hire uses.
 */
import { useQuery } from "@tanstack/react-query";
import { Bot } from "lucide-react";
import { useState, type ReactNode } from "react";
import { Link } from "react-router";
import { EmployeeAvatar } from "@/components/avatar";
import { Badge, Button, EmptyState, ErrorState, Field, Skeleton } from "@/components/ui";
import { APPROVAL_LABEL, TIER_LABEL, toolLabel } from "@/features/hire-from-profile/logic";
import type { JobSpec } from "@/features/hire-from-profile/types";
import { permissionItems } from "@/lib/extensions";
import { useT } from "@/lib/i18n";
import { offeredModel } from "@/lib/modelName";
import { useCompanies } from "@/lib/queries";
import { DetailHeader, DetailLayout, DetailSection, InfoBlock, type InfoRow } from "../components";
import { marketplacePath, type MarketplaceDetailProps } from "../registry";
import { AddButton, useReviewDialog } from "../skills/actions";
import { widens } from "../skills/logic";
import { agentKeys, agentMarketApi, type AgentMarketplace, type AgentMeta, type AgentPackage, type BuiltinAgent, type PackageAgent, type WithheldTool } from "./api";
import { AddToCompanyDialog, type AddTarget } from "./AddToCompanyDialog";
import { useAgentMarketplace } from "./AgentsList";
import { AGENT_ICON } from "./icons";
import { findEntry, isInstalled, modelFitSummary, provenanceOfEntry, skillCardKey, toolsGiven, withheldKey } from "./logic";
import "./agents.css";

export function AgentDetail({ itemId }: MarketplaceDetailProps) {
  const t = useT();
  const market = useAgentMarketplace();
  if (market.error) return <ErrorState error={market.error} title={t("marketplaceAgents.loadFailed")} onRetry={() => void market.refetch()} />;
  if (!market.data) return <Skeleton lines={8} />;
  return <AgentDetailView market={market.data} itemId={itemId} />;
}

export function AgentDetailView({ market, itemId }: { market: AgentMarketplace; itemId: string }) {
  const t = useT();
  const [adding, setAdding] = useState<AddTarget | null>(null);
  const entry = findEntry(market, itemId);
  if (!entry) {
    return (
      <EmptyState icon={Bot} title={t("marketplaceAgents.notFoundTitle")}>
        <p>{t("marketplaceAgents.notFoundBody")}</p>
        <Link to={marketplacePath("agents")}>{t("marketplace.back")}</Link>
      </EmptyState>
    );
  }
  const dialog = adding && <AddToCompanyDialog target={adding} onClose={() => setAdding(null)} />;
  if (entry.kind === "builtin") return <BuiltinDetail agent={entry.agent} onAdd={setAdding} dialog={dialog} />;
  return <PackageDetail pkg={entry.pkg} provenance={provenanceOfEntry(entry)} category={entry.category} onAdd={setAdding} dialog={dialog} />;
}

function BuiltinDetail({ agent, onAdd, dialog }: { agent: BuiltinAgent; onAdd: (t: AddTarget) => void; dialog: ReactNode }) {
  const t = useT();
  const spec = agent.profile.spec;
  const target: AddTarget = { key: agent.key, name: spec.title, addedTo: agent.added_to, withheld: [] };
  return (
    <DetailLayout
      backTo={marketplacePath("agents")}
      header={
        <DetailHeader
          name={spec.title}
          publisher="AmericanAI"
          provenance="official"
          summary={spec.summary}
          picture={<EmployeeAvatar id={agent.key} name={spec.title} size="lg" decorative />}
          actions={<AddToCompanyButton target={target} onAdd={onAdd} />}
        />
      }
      aside={
        <InfoBlock
          rows={[
            { label: t("marketplaceAgents.info.publisher"), value: "AmericanAI" },
            { label: t("marketplaceAgents.info.trust"), value: t("marketplaceAgents.trustOfficial") },
            { label: t("marketplaceAgents.info.source"), value: t("marketplaceAgents.builtInSource") },
            { label: t("marketplaceAgents.info.profile"), value: agent.profile.id },
          ]}
        />
      }
    >
      <ProfileSections spec={spec} meta={agent.meta} withheld={[]} fromPackage={false} />
      <ModelFitSection agentKey={agent.key} spec={spec} />
      {dialog}
    </DetailLayout>
  );
}

function AddToCompanyButton({ target, onAdd }: { target: AddTarget; onAdd: (t: AddTarget) => void }) {
  const t = useT();
  return (
    <Button size="sm" variant="primary" onClick={() => onAdd(target)} aria-label={t("marketplaceAgents.addToCompanyLabel", { name: target.name })}>
      {target.addedTo.length > 0 ? t("marketplaceAgents.inCompanies", { count: target.addedTo.length }) : t("marketplaceAgents.addToCompany")}
    </Button>
  );
}

function PackageDetail({ pkg, provenance, category, onAdd, dialog }: { pkg: AgentPackage; provenance: ReturnType<typeof provenanceOfEntry>; category: string; onAdd: (t: AddTarget) => void; dialog: ReactNode }) {
  const t = useT();
  const review = useReviewDialog();
  const m = pkg.market;
  const requested = m.permissions ? permissionItems(m.permissions) : null;
  const granted = pkg.granted ? permissionItems(pkg.granted) : null;
  const rows: InfoRow[] = [
    { label: t("marketplaceAgents.info.publisher"), value: m.publisher || null },
    { label: t("marketplaceAgents.info.trust"), value: t(`marketplaceAgents.trust.${m.trust.state}`) },
    { label: t("marketplaceAgents.info.version"), value: m.version },
    { label: t("marketplaceAgents.info.updated"), value: m.updated },
    { label: t("marketplaceAgents.info.source"), value: m.origin.kind === "source" ? `${m.origin.name} (${m.origin.location})` : m.origin.kind === "official" ? m.origin.url : t("marketplaceAgents.builtInSource") },
    { label: t("marketplaceAgents.info.package"), value: m.package_id },
  ];
  return (
    <DetailLayout
      backTo={marketplacePath("agents")}
      header={
        <DetailHeader
          name={m.name}
          publisher={m.publisher || t("marketplaceAgents.unknownPublisher")}
          provenance={provenance}
          version={m.version}
          summary={m.summary}
          icon={AGENT_ICON[category] ?? Bot}
          actions={<AddButton item={m} onReview={review.open} onShowReview={review.show} />}
        />
      }
      aside={<InfoBlock rows={rows} />}
    >
      {m.impersonation && (
        <DetailSection title={t("marketplaceAgents.impersonation")}>
          <p className="skill-warning">{t("marketplaceAgents.impersonationHint")}</p>
        </DetailSection>
      )}
      <DetailSection title={t("marketplaceAgents.about")}>
        <p className="selectable">{m.description}</p>
        <p className="muted">{t("marketplaceAgents.claimNote")}</p>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.requested")}>
        <PermissionList items={requested} unknownKey="marketplaceAgents.permissionsUnknown" />
        <h3 className="skill-subhead">{t("marketplaceAgents.hosts")}</h3>
        <HostList hosts={[...new Set([...(m.permissions?.network_hosts ?? []), ...m.network_hosts])]} />
        <p className="muted">{t("marketplaceAgents.reviewGate")}</p>
      </DetailSection>
      {pkg.granted && (
        <DetailSection title={t("marketplaceAgents.granted")}>
          <PermissionList items={granted} unknownKey="marketplaceAgents.permissionsUnknown" />
          <h3 className="skill-subhead">{t("marketplaceAgents.hosts")}</h3>
          <HostList hosts={pkg.granted.network_hosts} />
        </DetailSection>
      )}
      {(m.update || m.pending_diff) && (
        <DetailSection title={t("marketplaceAgents.update", { version: m.update?.version ?? m.pending_diff?.to_version ?? "" })}>
          {widens(m) ? <p className="skill-warning">{t("marketplaceAgents.updateWidens")}</p> : <p className="muted">{t("marketplaceAgents.updateSame")}</p>}
          {m.pending_diff && <p className="muted selectable">{m.pending_diff.summary}</p>}
        </DetailSection>
      )}
      <DetailSection title={t("marketplaceAgents.agentsInPackage")}>
        {!isInstalled(pkg) ? (
          <>
            <p className="muted">{t("marketplaceAgents.notInstalled")}</p>
            {m.agents.length > 0 && (
              <ul className="skill-list mono">
                {m.agents.map((a) => (
                  <li key={a}>{a}</li>
                ))}
              </ul>
            )}
          </>
        ) : pkg.problem ? (
          <p className="muted selectable">{pkg.problem}</p>
        ) : pkg.profiles.length === 0 ? (
          <p className="muted">{t("marketplaceAgents.noProfiles")}</p>
        ) : null}
      </DetailSection>
      {isInstalled(pkg) && pkg.profiles.map((p) => <PackageProfile key={p.key} profile={p} onAdd={onAdd} />)}
      {review.dialog}
      {dialog}
    </DetailLayout>
  );
}

function PackageProfile({ profile, onAdd }: { profile: PackageAgent; onAdd: (t: AddTarget) => void }) {
  const t = useT();
  if (!profile.spec) {
    return (
      <section className="market-detail-section agent-profile">
        <h2 className="mono">{profile.path}</h2>
        <p className="skill-error">{t("marketplaceAgents.unreadable")}</p>
        {profile.problem && <p className="muted selectable">{profile.problem}</p>}
      </section>
    );
  }
  const spec = profile.spec;
  const target: AddTarget = { key: profile.key, name: spec.title, addedTo: profile.added_to, withheld: profile.tools_withheld };
  return (
    <section className="market-detail-section agent-profile">
      <div className="agent-profile-head">
        <h2>{spec.title}</h2>
        <AddToCompanyButton target={target} onAdd={onAdd} />
      </div>
      <p className="selectable">{spec.summary}</p>
      <ProfileSections spec={spec} meta={profile.meta} withheld={profile.tools_withheld} fromPackage />
      <ModelFitSection agentKey={profile.key} spec={spec} />
    </section>
  );
}

/** The job profile: duties, skills, tools, model class, approval, report format and instructions. */
export function ProfileSections({ spec, meta, withheld, fromPackage }: { spec: JobSpec; meta: AgentMeta; withheld: WithheldTool[]; fromPackage: boolean }) {
  const t = useT();
  const given = toolsGiven(spec, withheld);
  return (
    <>
      {spec.requires_authorisation && (
        <DetailSection title={t("marketplaceAgents.authorisation")}>
          <p className="skill-warning">{t("marketplaceAgents.authorisationBody")}</p>
        </DetailSection>
      )}
      <DetailSection title={t("marketplaceAgents.duties")}>
        <ul className="skill-list">
          {spec.duties.map((d) => (
            <li key={d}>{d}</li>
          ))}
        </ul>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.skills")}>
        <ul className="skill-list">
          {spec.skills.map((s) => (
            <li key={s.name}>
              {s.name} <span className="muted">{t("marketplaceAgents.level", { level: s.level })}</span>
            </li>
          ))}
        </ul>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.tools")}>
        {given.length === 0 ? (
          <p className="muted">{t("marketplaceAgents.noTools")}</p>
        ) : (
          <ul className="skill-list">
            {given.map((tool) => (
              <li key={tool}>
                {toolLabel(tool)} <span className="muted mono">{tool}</span>
              </li>
            ))}
          </ul>
        )}
        {withheld.length > 0 && (
          <>
            <h3 className="skill-subhead">{t("marketplaceAgents.withheldTitle")}</h3>
            <ul className="skill-list">
              {withheld.map((w) => (
                <li key={w.tool}>
                  <span className="mono">{w.tool}</span> <span className="muted">{t(withheldKey(w))}</span>
                </li>
              ))}
            </ul>
          </>
        )}
        <p className="muted">{t("marketplaceAgents.policyNote")}</p>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.recommendedSkills")}>
        {meta.recommended_skills.length === 0 ? (
          <p className="muted">{t("marketplaceAgents.noRecommendedSkills")}</p>
        ) : (
          <ul className="skill-list">
            {meta.recommended_skills.map((s) => {
              const card = skillCardKey(s, fromPackage);
              return <li key={s}>{card ? <Link to={marketplacePath("skills", card)}>{s}</Link> : <span className="mono">{s}</span>}</li>;
            })}
          </ul>
        )}
        <p className="muted">{t("marketplaceAgents.recommendedSkillsNote")}</p>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.workStyle")}>
        <dl className="agent-facts">
          <dt>{t("marketplaceAgents.modelClass")}</dt>
          <dd>
            {TIER_LABEL[spec.min_tier]} <span className="muted">{t("marketplaceAgents.modelClassHint")}</span>
          </dd>
          <dt>{t("marketplaceAgents.vision")}</dt>
          <dd>{spec.needs_vision ? t("marketplaceAgents.visionYes") : t("marketplaceAgents.visionNo")}</dd>
          <dt>{t("marketplaceAgents.approval")}</dt>
          <dd>{APPROVAL_LABEL[spec.approval_policy]}</dd>
        </dl>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.never")}>{meta.never ? <p className="selectable">{meta.never}</p> : <p className="muted">{t("marketplaceAgents.neverMissing")}</p>}</DetailSection>
      <DetailSection title={t("marketplaceAgents.deliverable")}>
        <p className="selectable agent-pre">{spec.deliverable}</p>
      </DetailSection>
      <DetailSection title={t("marketplaceAgents.instructions")}>
        <details className="agent-instructions">
          <summary>{t("marketplaceAgents.showInstructions")}</summary>
          <pre className="selectable agent-pre">{spec.instructions}</pre>
        </details>
        {fromPackage && <p className="muted">{t("marketplaceAgents.instructionsUntrusted")}</p>}
      </DetailSection>
    </>
  );
}

/** Which of the user's own connected models fit the agent's class, per company rules. */
export function ModelFitSection({ agentKey, spec }: { agentKey: string; spec: JobSpec }) {
  const t = useT();
  const companies = useCompanies();
  const list = companies.data ?? [];
  const [picked, setPicked] = useState<string | null>(null);
  const companyId = picked ?? list[0]?.id ?? null;
  const fit = useQuery({
    queryKey: agentKeys.modelFit(agentKey, companyId ?? ""),
    queryFn: () => agentMarketApi.modelFit(agentKey, companyId ?? ""),
    enabled: companyId !== null,
  });
  return (
    <DetailSection title={t("marketplaceAgents.modelFit")}>
      <p className="muted">{t("marketplaceAgents.modelFitIntro", { tier: TIER_LABEL[spec.min_tier] })}</p>
      {list.length > 1 && (
        <Field label={t("marketplaceAgents.forCompany")}>
          {(p) => (
            <select className="select agent-company-select" value={companyId ?? ""} onChange={(e) => setPicked(e.target.value)} {...p}>
              {list.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </select>
          )}
        </Field>
      )}
      {companies.error ? (
        <ErrorState compact error={companies.error} title={t("marketplaceAgents.companiesFailed")} />
      ) : !companies.data ? (
        <Skeleton lines={2} />
      ) : companyId === null ? (
        <p className="muted">{t("marketplaceAgents.modelFitNoCompany")}</p>
      ) : fit.error ? (
        <ErrorState compact error={fit.error} title={t("marketplaceAgents.modelFitFailed")} onRetry={() => void fit.refetch()} />
      ) : !fit.data ? (
        <Skeleton lines={2} />
      ) : (
        <ModelFitList models={fit.data} />
      )}
    </DetailSection>
  );
}

export function ModelFitList({ models }: { models: Parameters<typeof modelFitSummary>[0] }) {
  const t = useT();
  const s = modelFitSummary(models);
  if (s.state === "none_connected") return <p className="muted">{t("marketplaceAgents.modelFitNoneConnected")}</p>;
  if (s.state === "none_fits") return <p className="skill-warning">{t("marketplaceAgents.modelFitNone", { total: s.total })}</p>;
  if (s.state === "may_choose") {
    return (
      <>
        <p>{t("marketplaceAgents.modelFitMayChoose", { total: s.total })}</p>
        <ul className="skill-list">
          {s.models.map((m) => (
            <li key={`${m.account_id}:${m.model_id}`}>
              {offeredModel(m).name} {offeredModel(m).source && <span className="muted">{offeredModel(m).source}</span>} <Badge tone="neutral">{TIER_LABEL[m.tier]}</Badge>
              {m.can_check_tools && <span className="muted"> {t("marketplaceAgents.modelFitCheck")}</span>}
            </li>
          ))}
        </ul>
      </>
    );
  }
  return (
    <>
      <p>{t("marketplaceAgents.modelFitSome", { count: s.eligible.length, total: s.total })}</p>
      <ul className="skill-list">
        {s.eligible.map((m) => (
          <li key={`${m.account_id}:${m.model_id}`}>
            {offeredModel(m).name} {offeredModel(m).source && <span className="muted">{offeredModel(m).source}</span>} <Badge tone="neutral">{TIER_LABEL[m.tier]}</Badge>
          </li>
        ))}
      </ul>
    </>
  );
}

function PermissionList({ items, unknownKey }: { items: { key: string; label: string }[] | null; unknownKey: string }) {
  const t = useT();
  if (items === null) return <p className="muted">{t(unknownKey)}</p>;
  if (items.length === 0) return <p className="muted">{t("marketplaceAgents.permissionsNone")}</p>;
  return (
    <ul className="skill-list">
      {items.map((p) => (
        <li key={p.key}>{p.label}</li>
      ))}
    </ul>
  );
}

function HostList({ hosts }: { hosts: string[] }) {
  const t = useT();
  if (hosts.length === 0) return <p className="muted">{t("marketplaceAgents.hostsNone")}</p>;
  return (
    <ul className="skill-list mono">
      {hosts.map((h) => (
        <li key={h}>{h}</li>
      ))}
    </ul>
  );
}


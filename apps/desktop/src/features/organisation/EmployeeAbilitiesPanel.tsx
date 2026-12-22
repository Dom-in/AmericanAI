import { TIER_LABEL, tierFromRating } from "@/features/fallback-blocks/logic";
import { toolLabel } from "@/features/hire-from-profile/logic";
import { RulesLink } from "@/features/permissions/RulesLink";
import type { EmployeeProfileView } from "@/lib/api";
import { t as tt } from "@/lib/i18n";
import { modelName } from "@/lib/modelName";
import { useModels } from "@/lib/queries";
import { AskRuleSelect } from "./AskRule";

/** Skills, responsibilities, authority, tools, model policy and workload. */
export function EmployeeAbilitiesPanel({ view }: { view: EmployeeProfileView }) {
  const e = view.employee;
  const models = useModels();
  return (
    <section className="panel">
      <header className="panel-head">
        <h2>{tt("org.abilities")}</h2>
      </header>
      <div className="panel-body">
        <dl className="dl">
          <dt>{tt("org.skills")}</dt>
          <dd className="chip-row">
            {e.profile.skills.length === 0 ? (
              <span className="muted">{tt("org.noneRecorded")}</span>
            ) : (
              e.profile.skills.map((s) => (
                <span key={s.name} className="tag" title={tt("org.levelOf5", { level: s.level })}>
                  {s.name} <span className="faint num">{s.level}</span>
                </span>
              ))
            )}
          </dd>
          <dt>{tt("org.responsibilities")}</dt>
          <dd>
            {e.profile.responsibilities.length === 0 ? (
              <span className="muted">{tt("org.noneRecorded")}</span>
            ) : (
              <ul className="plain-list">
                {e.profile.responsibilities.map((r) => (
                  <li key={r}>{r}</li>
                ))}
              </ul>
            )}
          </dd>
          <dt>{tt("org.mayDecide")}</dt>
          <dd>
            {e.status === "retired" ? tt(`companies.policy.${view.approval_policy}`) : <AskRuleSelect id={e.id} name={e.name} company={view.company_approval_policy} rule={view.approval_policy} />}
          </dd>
          <dt>{tt("org.tools")}</dt>
          <dd className="chip-row">
            {view.effective_tools.length === 0 ? (
              <span className="muted">{tt("org.noTools")}</span>
            ) : (
              view.effective_tools.map((t) => (
                <span key={t} className={toolLabel(t) === t ? "tag mono" : "tag"} title={t}>
                  {toolLabel(t)}
                </span>
              ))
            )}
            {view.unbacked_tools.length > 0 && (
              <span className="muted">
                {tt("org.notInVersion")} <span className="mono">{view.unbacked_tools.join(", ")}</span>
              </span>
            )}
            {e.status !== "retired" && <RulesLink companyId={e.company_id} person={e} />}
          </dd>
          <dt>{tt("org.modelPolicy")}</dt>
          <dd>
            {tt("org.tierPreferred", { tier: TIER_LABEL[tierFromRating(e.profile.model_policy.preferred_tier)] })}
            {e.profile.model_policy.requires_tools ? ` · ${tt("org.needsTools")}` : ""}
            {e.profile.model_policy.requires_vision ? ` · ${tt("org.needsVision")}` : ""}
            {e.profile.model_policy.allow_local_only ? ` · ${tt("org.localOnly")}` : ""}
            {e.profile.model_policy.preferred_models.length > 0 ? ` · ${tt("org.prefers", { list: [...new Set(e.profile.model_policy.preferred_models.map((id) => modelName(models.data, id)))].join(", ") })}` : ""}
          </dd>
          {view.workload && (
            <>
              <dt>{tt("org.workload")}</dt>
              <dd className="num">
                {tt("org.workloadLine", { active: view.workload.active, completed: view.workload.completed, failed: view.workload.failed })}
                {view.workload.overdue > 0 ? ` · ${tt("org.overdue", { n: view.workload.overdue })}` : ""}
              </dd>
            </>
          )}
        </dl>
      </div>
    </section>
  );
}

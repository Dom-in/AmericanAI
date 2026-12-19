/** Read-only views of a job profile, the Reverse Engineer rules and the stated-purpose form. */
import { Eye, ShieldAlert, ShieldCheck } from "lucide-react";
import { useId, type KeyboardEvent } from "react";
import { Badge, cx } from "@/components/ui";
import { plural, useT } from "@/lib/i18n";
import { APPROVAL_LABEL, PURPOSE_LABEL, REVERSE_ENGINEER_RULES, TIER_LABEL, isReverseEngineer, keySkills, purposeProblems, toolLabel, type PurposeDraft } from "./logic";
import { ANALYSIS_PURPOSES, LIMITS, RE_TOOLS, RE_TOOL_IDS, type AnalysisPurpose, type JobProfile, type ModelTier } from "./types";

export function TierBadge({ tier, prefix }: { tier: ModelTier; prefix?: string }) {
  return (
    <span className={cx("hfp-tier", `hfp-tier-${tier}`)}>
      {prefix ? `${prefix} ` : ""}
      {TIER_LABEL[tier]}
    </span>
  );
}

/** Minimum model, vision and authorisation markers. */
export function ProfileBadges({ profile }: { profile: JobProfile }) {
  const t = useT();
  const s = profile.spec;
  return (
    <span className="hfp-badges">
      <TierBadge tier={s.min_tier} prefix={t("hireFromProfile.needs")} />
      {s.needs_vision && (
        <Badge>
          <Eye size={11} aria-hidden /> {t("hireFromProfile.vision")}
        </Badge>
      )}
      {s.requires_authorisation && <Badge tone="warn">{t("hireFromProfile.needsPurpose")}</Badge>}
      {profile.origin === "custom" && <Badge tone="accent">{t("hireFromProfile.custom")}</Badge>}
    </span>
  );
}

/** The Reverse Engineer's rules, shown before anything else about the job. */
export function ReverseEngineerRules() {
  const t = useT();
  return (
    <section className="hfp-rules" aria-label={t("hireFromProfile.rulesLabel")}>
      <h4 className="hfp-rules-title">
        <ShieldAlert size={15} aria-hidden /> {t("hireFromProfile.rulesTitle")}
      </h4>
      <ul>
        {REVERSE_ENGINEER_RULES.map((r) => (
          <li key={r.title}>
            <strong>{t("hireFromProfile.ruleTitle", { title: r.title })}</strong> {r.detail}
          </li>
        ))}
      </ul>
    </section>
  );
}

/** Everything about a profile, for the gallery preview and the manager. */
export function ProfilePreview({ profile }: { profile: JobProfile }) {
  const t = useT();
  const s = profile.spec;
  const reTools = s.tools.filter((t) => RE_TOOLS.includes(t));
  return (
    <article className="hfp-preview" aria-label={t("hireFromProfile.profileLabel", { title: s.title })}>
      <header className="hfp-preview-head">
        <h3>{s.title}</h3>
        <ProfileBadges profile={profile} />
      </header>
      {isReverseEngineer(profile) && <ReverseEngineerRules />}
      <p className="hfp-summary">{s.summary}</p>
      <dl className="hfp-facts">
        <dt>{t("hireFromProfile.minModel")}</dt>
        <dd>
          {t(s.needs_vision ? "hireFromProfile.orBetterVision" : "hireFromProfile.orBetter", { tier: TIER_LABEL[s.min_tier] })}
        </dd>
        <dt>{t("hireFromProfile.approvalTitle")}</dt>
        <dd>{t("hireFromProfile.approvalStance", { policy: APPROVAL_LABEL[s.approval_policy] })}</dd>
        <dt>{t("hireFromProfile.field.deliverable")}</dt>
        <dd className="hfp-pre">{s.deliverable}</dd>
      </dl>
      <h4 className="hfp-subhead">{t("hireFromProfile.duties")}</h4>
      <ul className="hfp-list">
        {s.duties.map((d) => (
          <li key={d}>{d}</li>
        ))}
      </ul>
      <h4 className="hfp-subhead">{t("hireFromProfile.skills")}</h4>
      <ul className="hfp-chips">
        {s.skills.map((k) => (
          <li key={k.name} className="hfp-chip">
            {k.name} <span className="hfp-level num">{k.level}/5</span>
          </li>
        ))}
      </ul>
      <h4 className="hfp-subhead">{t("hireFromProfile.toolsItGets")}</h4>
      <ul className="hfp-chips">
        {s.tools.map((t) => (
          <li key={t} className="hfp-chip">
            <span className="mono">{t}</span>
            {toolLabel(t) !== t && <span className="hfp-chip-note">{toolLabel(t)}</span>}
          </li>
        ))}
      </ul>
      {reTools.length > 0 && (
        <p className="hfp-faint">
          {t("hireFromProfile.reGrants", { tools: reTools.join(", "), ids: RE_TOOL_IDS.join(", ") })}
        </p>
      )}
      <details className="hfp-instructions" open>
        <summary>{t("hireFromProfile.field.instructions")}</summary>
        <div className="hfp-pre hfp-instructions-text selectable">{s.instructions}</div>
      </details>
    </article>
  );
}

/** Roving-tabindex props from `useRoving` (lib/roving.ts): the card group is one Tab stop, arrow keys move and select. */
export interface RovingItemProps {
  ref: (el: HTMLElement | null) => void;
  tabIndex: number;
  onKeyDown: (e: KeyboardEvent<HTMLElement>) => void;
}

/** One gallery card: a radio in the "Job profiles" radio group. */
export function ProfileCard({ profile, selected, onSelect, roving }: { profile: JobProfile; selected: boolean; onSelect: () => void; roving?: RovingItemProps }) {
  const t = useT();
  const s = profile.spec;
  return (
    <button type="button" role="radio" aria-checked={selected} className={cx("hfp-card", selected && "is-selected")} onClick={onSelect} {...roving}>
      <span className="hfp-card-head">
        <span className="hfp-card-title">{s.title}</span>
        <TierBadge tier={s.min_tier} />
      </span>
      <span className="hfp-card-summary">{s.summary}</span>
      <span className="hfp-card-meta">
        {keySkills(s).map((k) => k.name).join(" · ")}
      </span>
      <span className="hfp-card-meta">
        {plural("hireFromProfile.toolCount", s.tools.length)}
        {s.requires_authorisation ? ` · ${t("hireFromProfile.needsPurposeLower")}` : ""}
        {isReverseEngineer(profile) ? ` · ${t("hireFromProfile.staticOnly")}` : ""}
      </span>
    </button>
  );
}

/** The owner's stated purpose for analysis work (Reverse Engineer, Security Auditor). */
export function PurposeForm({ value, onChange, showProblems }: { value: PurposeDraft; onChange: (next: PurposeDraft) => void; showProblems: boolean }) {
  const t = useT();
  const id = useId();
  const problems = showProblems ? purposeProblems(value) : [];
  return (
    // Problems are static text tied to the group; they are announced once, when Hire is pressed (HireDialog).
    <fieldset className="hfp-purpose" aria-describedby={problems.length > 0 ? `${id}-problems` : undefined}>
      <legend>
        <ShieldCheck size={14} aria-hidden /> {t("hireFromProfile.purposeTitle")}
      </legend>
      <p className="hfp-faint">{t("hireFromProfile.purposeIntro")}</p>
      <div className="field">
        <label className="field-label" htmlFor={`${id}-purpose`}>
          {t("hireFromProfile.purposeLabel")}
        </label>
        <select id={`${id}-purpose`} className="select" value={value.purpose ?? ""} onChange={(e) => onChange({ ...value, purpose: (e.target.value || null) as AnalysisPurpose | null })}>
          <option value="">{t("hireFromProfile.choosePurposeOption")}</option>
          {ANALYSIS_PURPOSES.map((p) => (
            <option key={p} value={p}>
              {PURPOSE_LABEL[p]}
            </option>
          ))}
        </select>
      </div>
      <div className="field">
        <label className="field-label" htmlFor={`${id}-statement`}>
          {t("hireFromProfile.statementLabel")}
        </label>
        <textarea
          id={`${id}-statement`}
          className="textarea"
          rows={3}
          maxLength={LIMITS.statementMax}
          value={value.statement}
          placeholder={t("hireFromProfile.statementPlaceholder")}
          onChange={(e) => onChange({ ...value, statement: e.target.value })}
        />
      </div>
      <label className="hfp-check">
        <input type="checkbox" checked={value.rights_confirmed} onChange={(e) => onChange({ ...value, rights_confirmed: e.target.checked })} />
        <span>{t("hireFromProfile.rightsConfirm")}</span>
      </label>
      {problems.length > 0 && (
        <ul className="hfp-problems" id={`${id}-problems`}>
          {problems.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      )}
    </fieldset>
  );
}

/** One snap-together block of the fallback chain, with its condition slot and problems. */
import { ArrowDown, ArrowUp, CircleStop, GripVertical, Hand, Hourglass, Play, Trash2, X } from "lucide-react";
import { forwardRef, type KeyboardEvent, type PointerEvent } from "react";
import { IconButton, StatusDot, cx } from "@/components/ui";
import { t as translate, useT } from "@/lib/i18n";
import {
  CONDITION_HINT,
  CONDITION_LABEL,
  MAX_ATTEMPTS,
  MAX_WAIT_SECONDS,
  SEVERITY_LABEL,
  STEP_LABEL,
  TIER_LABEL,
  accountsFor,
  describeStep,
  targetAccountLabel,
  targetTitle,
  tierOf,
  type Issue,
} from "./logic";
import type { ChainStep, FailureCondition, ModelOption, StepEligibility, Tier, TryStep, TryTarget } from "./types";
import { FAILURE_CONDITIONS } from "./types";

export function TierBadge({ tier }: { tier: Tier | null }) {
  const t = useT();
  if (tier == null) return <span className="fb-tier fb-tier-missing">{t("fallbackBlocks.notInList")}</span>;
  return (
    <span className={cx("fb-tier", `fb-tier-${tier}`)}>
      {TIER_LABEL[tier]}
    </span>
  );
}

/** One problem. Errors and warnings differ in shape and spoken prefix, not only in colour. */
export function IssueItem({ issue }: { issue: Issue }) {
  const t = useT();
  const error = issue.severity === "error";
  return (
    <li className={cx("fb-issue", error ? "fb-issue-error" : "fb-issue-warn")}>
      <StatusDot tone={error ? "danger" : "warn"} label={t("fallbackBlocks.severityPrefix", { label: SEVERITY_LABEL[issue.severity] })} className="fb-issue-mark" />
      <span>{issue.message}</span>
    </li>
  );
}

/** Eligibility for this employee's role. `undefined` means not checked yet. */
export function EligibilityMark({ verdict, roleLabel }: { verdict: StepEligibility | undefined; roleLabel: string }) {
  const t = useT();
  if (verdict === undefined) return <span className="fb-elig fb-elig-pending">{t("fallbackBlocks.eligChecking")}</span>;
  // The owner's choice first: a model that still fails a rule never shows the plain green "Allowed" mark.
  if (verdict.advice === true) return <span className="fb-elig fb-elig-warn">{t("ownerChoice.eligWarned")}</span>;
  if (verdict.eligible && verdict.owner_choice === true) return <span className="fb-elig fb-elig-warn">{t("ownerChoice.eligChosen")}</span>;
  if (verdict.eligible) return <span className="fb-elig fb-elig-ok">{t("fallbackBlocks.eligAllowed", { role: roleLabel })}</span>;
  return <span className="fb-elig fb-elig-no">{t("fallbackBlocks.eligNotAllowed", { role: roleLabel })}</span>;
}

interface ChainBlockProps {
  step: ChainStep;
  index: number;
  count: number;
  models: readonly ModelOption[];
  roleLabel: string;
  verdict: StepEligibility | undefined;
  issues: readonly Issue[];
  /** Roving tab stop: only one block is in the tab order. */
  tabbable: boolean;
  dragging: boolean;
  dragOffset: number;
  dropMark: "before" | "after" | null;
  canMoveUp: boolean;
  canMoveDown: boolean;
  onFocus: () => void;
  onKeyDown: (e: KeyboardEvent<HTMLDivElement>) => void;
  onHandlePointerDown: (e: PointerEvent<HTMLElement>) => void;
  onHandlePointerMove: (e: PointerEvent<HTMLElement>) => void;
  onHandlePointerUp: (e: PointerEvent<HTMLElement>) => void;
  onHandlePointerCancel: () => void;
  onMove: (delta: -1 | 1) => void;
  onRemove: () => void;
  onChange: (next: ChainStep, coalesceKey: string | null) => void;
}

const ICON = { try: Play, wait: Hourglass, ask_owner: Hand, stop: CircleStop } as const;

export const ChainBlock = forwardRef<HTMLDivElement, ChainBlockProps>(function ChainBlock(p, ref) {
  const t = useT();
  const { step, models } = p;
  const Icon = ICON[step.type];
  const errors = p.issues.filter((i) => i.severity === "error");
  const warnings = p.issues.filter((i) => i.severity === "warning");
  const ineligible = p.verdict !== undefined && !p.verdict.eligible && p.verdict.advice !== true;
  const end = step.type === "ask_owner" || step.type === "stop";
  const local = step.type === "try" && step.target.kind === "local";
  const issueId = `fb-issues-${step.id}`;
  const labelKey = ineligible ? "fallbackBlocks.blockNotAllowed" : errors.length ? "fallbackBlocks.blockProblems" : "fallbackBlocks.blockLabel";

  return (
    <div
      ref={ref}
      className={cx(
        "fb-block",
        `fb-block-${step.type}`,
        local && "fb-block-local",
        end && "fb-block-end",
        (ineligible || errors.length > 0) && "fb-block-invalid",
        ineligible && "fb-block-ineligible",
        p.dragging && "is-dragging",
        p.dropMark === "before" && "fb-drop-before",
        p.dropMark === "after" && "fb-drop-after",
      )}
      style={p.dragging ? { transform: `translateY(${p.dragOffset}px)` } : undefined}
      tabIndex={p.tabbable ? 0 : -1}
      role="group"
      aria-roledescription={t("fallbackBlocks.blockRole")}
      aria-label={t(labelKey, { n: p.index + 1, total: p.count, description: describeStep(step, models) })}
      aria-describedby={p.issues.length > 0 ? issueId : undefined}
      onFocus={(e) => {
        if (e.target === e.currentTarget) p.onFocus();
      }}
      onKeyDown={p.onKeyDown}
    >
      <div className="fb-block-head">
        {!end ? (
          // A pointer-only grip, not a control: keyboard users move blocks with Alt+Up/Down (shown in the hint line).
          <span className="fb-handle" aria-hidden onPointerDown={p.onHandlePointerDown} onPointerMove={p.onHandlePointerMove} onPointerUp={p.onHandlePointerUp} onPointerCancel={p.onHandlePointerCancel}>
            <GripVertical size={14} aria-hidden />
          </span>
        ) : (
          <span className="fb-handle fb-handle-fixed" aria-hidden />
        )}
        <span className="fb-step-no num" aria-hidden>
          {p.index + 1}
        </span>
        <span className="fb-kind">
          <Icon size={13} aria-hidden />
          {local ? t("fallbackBlocks.tryLocal") : STEP_LABEL[step.type]}
        </span>
        <span className="fb-title">{headline(step, models)}</span>
        {step.type === "try" && <TierBadge tier={tierOf(models, step.target)} />}
        {step.type === "try" && <EligibilityMark verdict={p.verdict} roleLabel={p.roleLabel} />}
        <span className="fb-block-actions">
          {!end && <IconButton icon={ArrowUp} label={t("fallbackBlocks.moveUp")} size={13} disabled={!p.canMoveUp} onClick={() => p.onMove(-1)} tabIndex={-1} />}
          {!end && <IconButton icon={ArrowDown} label={t("fallbackBlocks.moveDown")} size={13} disabled={!p.canMoveDown} onClick={() => p.onMove(1)} tabIndex={-1} />}
          <IconButton icon={Trash2} label={t("fallbackBlocks.removeBlock")} size={13} onClick={p.onRemove} tabIndex={-1} />
        </span>
      </div>

      {step.type === "try" && <TryBody step={step} models={models} onChange={p.onChange} />}
      {step.type === "wait" && (
        <div className="fb-block-body fb-row">
          <label className="fb-inline-field">
            <span>{t("fallbackBlocks.waitLabel")}</span>
            <input
              className="input fb-num-input num"
              type="number"
              min={1}
              max={MAX_WAIT_SECONDS}
              step={1}
              value={Number.isFinite(step.seconds) ? step.seconds : ""}
              aria-label={t("fallbackBlocks.secondsToWait")}
              onChange={(e) => p.onChange({ ...step, seconds: e.target.valueAsNumber }, `wait:${step.id}`)}
            />
            <span>{t("fallbackBlocks.secondsBefore")}</span>
          </label>
        </div>
      )}
      {step.type === "ask_owner" && <p className="fb-block-body fb-end-text">{t("fallbackBlocks.askBody")}</p>}
      {step.type === "stop" && <p className="fb-block-body fb-end-text">{t("fallbackBlocks.stopBody")}</p>}

      {p.issues.length > 0 && (
        <ul className="fb-issues" id={issueId}>
          {[...errors, ...warnings].map((i) => (
            <IssueItem key={i.message} issue={i} />
          ))}
        </ul>
      )}
    </div>
  );
});

/** What each failure condition means: visible text, so the chips need no tooltip. */
export function ConditionsHelp() {
  const t = useT();
  return (
    <details className="fb-conditions-help">
      <summary>{t("fallbackBlocks.conditionsHelp")}</summary>
      <dl>
        {FAILURE_CONDITIONS.map((c) => (
          <div key={c} className="fb-conditions-help-row">
            <dt>{CONDITION_LABEL[c]}</dt>
            <dd>{CONDITION_HINT[c]}</dd>
          </div>
        ))}
      </dl>
    </details>
  );
}

function headline(step: ChainStep, models: readonly ModelOption[]): string {
  if (step.type === "try") return targetTitle(models, step.target);
  if (step.type === "wait") return translate("fallbackBlocks.backOff");
  if (step.type === "ask_owner") return translate("fallbackBlocks.waitForOwner");
  return translate("fallbackBlocks.endHere");
}

function TryBody({ step, models, onChange }: { step: TryStep; models: readonly ModelOption[]; onChange: (next: ChainStep, key: string | null) => void }) {
  const t = useT();
  const accounts = accountsFor(models, step.target);
  const providerName = accounts[0]?.provider_name;
  const value = step.target.kind === "provider" ? "*" : step.target.account_id;
  const remaining = FAILURE_CONDITIONS.filter((c) => !step.on_failure.includes(c));

  const setAccount = (v: string) => {
    let target: TryTarget;
    if (v === "*") {
      const provider = step.target.kind === "provider" ? step.target.provider : (accounts[0]?.provider ?? "");
      target = { kind: "provider", provider, model_id: step.target.model_id };
    } else {
      target = { kind: step.target.kind === "local" ? "local" : "account", account_id: v, model_id: step.target.model_id };
    }
    onChange({ ...step, target }, null);
  };
  const addCondition = (c: FailureCondition) => onChange({ ...step, on_failure: FAILURE_CONDITIONS.filter((x) => x === c || step.on_failure.includes(x)) }, null);
  const removeCondition = (c: FailureCondition) => onChange({ ...step, on_failure: step.on_failure.filter((x) => x !== c) }, null);

  return (
    <>
      <div className="fb-block-body fb-row">
        <label className="fb-inline-field">
          <span>{t("fallbackBlocks.on")}</span>
          {accounts.length > 0 ? (
            <select className="select fb-account" value={value} aria-label={t("fallbackBlocks.account")} onChange={(e) => setAccount(e.target.value)}>
              {step.target.kind !== "local" && <option value="*">{t("fallbackBlocks.anyProviderAccount", { provider: providerName ?? t("fallbackBlocks.provider") })}</option>}
              {accounts.map((a) => (
                <option key={a.account_id} value={a.account_id}>
                  {a.account_name}
                  {a.available ? "" : t("fallbackBlocks.notAvailableSuffix")}
                </option>
              ))}
            </select>
          ) : (
            <span className="fb-muted">{targetAccountLabel(models, step.target)}</span>
          )}
        </label>
        <label className="fb-inline-field">
          <span>{t("fallbackBlocks.attempts")}</span>
          <input
            className="input fb-num-input num"
            type="number"
            min={1}
            max={MAX_ATTEMPTS}
            step={1}
            value={Number.isFinite(step.max_attempts) ? step.max_attempts : ""}
            aria-label={t("fallbackBlocks.attemptsLabel")}
            onChange={(e) => onChange({ ...step, max_attempts: e.target.valueAsNumber }, `attempts:${step.id}`)}
          />
        </label>
      </div>
      <div className="fb-slot" role="group" aria-label={t("fallbackBlocks.moveOnWhen")}>
        <span className="fb-slot-label">{t("fallbackBlocks.ifFailsWith")}</span>
        <ul className="fb-conditions">
          {step.on_failure.map((c) => (
            <li key={c} className={cx("fb-condition", c === "any" && "fb-condition-any")}>
              <span>{CONDITION_LABEL[c]}</span>
              <button type="button" className="fb-condition-remove" aria-label={t("fallbackBlocks.removeCondition", { condition: CONDITION_LABEL[c] })} onClick={() => removeCondition(c)}>
                <X size={11} aria-hidden />
              </button>
            </li>
          ))}
        </ul>
        {remaining.length > 0 && (
          <select
            className="select fb-add-condition"
            value=""
            aria-label={t("fallbackBlocks.addConditionLabel")}
            onChange={(e) => {
              if (e.target.value) addCondition(e.target.value as FailureCondition);
            }}
          >
            <option value="">{t("fallbackBlocks.addCondition")}</option>
            {remaining.map((c) => (
              <option key={c} value={c}>
                {CONDITION_LABEL[c]}
              </option>
            ))}
          </select>
        )}
        <span className="fb-slot-then">{t("fallbackBlocks.thenNext")}</span>
      </div>
    </>
  );
}

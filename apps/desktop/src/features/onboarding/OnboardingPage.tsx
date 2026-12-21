/**
 * Getting started: four steps from an empty install to a reviewed first task.
 * Each step is marked done from backend data (see `lib/onboarding.ts`); the
 * buttons here only start the work, they never tick a step themselves.
 */
import { Check, ChevronDown } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useNavigate } from "react-router";
import { Button, ErrorState, Page, Skeleton, Status, cx, type Tone } from "@/components/ui";
import { plural, useT } from "@/lib/i18n";
import { ONBOARDING_STEPS, setOnboardingDismissed, type OnboardingProgress, type StepId } from "@/lib/onboarding";
import { useCompanies } from "@/lib/queries";
import { FirstRunScreen } from "@/features/first-run/FirstRunScreen";
import { useOnboarding } from "./useOnboarding";
import { AiStep } from "./AiStep";
import { LanguageStep } from "./LanguageStep";
import { CompanyStep, TaskStep } from "./WorkSteps";
import { PHASES, ReviewStep } from "./ReviewStep";
import "./onboarding.css";

/** `/welcome`: the guided start while there is no company, the checklist after that. */
export function OnboardingPage() {
  const navigate = useNavigate();
  const companies = useCompanies();
  // Decided once, so the company made on the way does not swap the screen.
  const [start, setStart] = useState<boolean | null>(null);
  const count = companies.data?.length;
  useEffect(() => {
    if (start === null && count !== undefined) setStart(count === 0);
  }, [start, count]);
  if (start) return <FirstRunScreen onFinish={(path) => void navigate(path)} />;
  return <Checklist />;
}

function Checklist() {
  const t = useT();
  const navigate = useNavigate();
  const { progress, error, retry } = useOnboarding();
  // `null` follows the current step; "none" means the owner folded every step away.
  const [open, setOpen] = useState<StepId | "none" | null>(null);
  const shown = open === "none" ? null : (open ?? progress?.current ?? null);
  const position = progress?.current ? ONBOARDING_STEPS.findIndex((s) => s.id === progress.current) + 1 : null;

  const skip = () => {
    setOnboardingDismissed(true);
    navigate("/");
  };

  // Seeing the guide means the owner wants it: clear an earlier "skip".
  useEffect(() => setOnboardingDismissed(false), []);

  return (
    <Page
      title={t("onboarding.gettingStarted")}
      description={t("onboarding.page.description")}
      actions={
        <Button variant="ghost" onClick={skip}>
          {progress?.complete ? t("onboarding.page.close") : t("onboarding.page.skip")}
        </Button>
      }
    >
      <div className="onboard">
        <LanguageStep />
        {error && <ErrorState error={error} title={t("onboarding.page.unreadable")} onRetry={retry} />}
        {!progress && !error && <Skeleton lines={6} />}
        {progress && (
          <>
            <p className="onboard-count" aria-live="polite">
              {position ? t("onboarding.page.position", { position, total: ONBOARDING_STEPS.length }) : t("onboarding.page.allFour")}
              <span className="faint"> · {plural("onboarding.page.nDone", progress.doneCount)}</span>
            </p>
            <ol className="onboard-steps">
              {progress.steps.map((step, i) => (
                <li key={step.id} className={cx("onboard-step", `is-${step.state}`, shown === step.id && "is-open")}>
                  <button type="button" className="onboard-step-head" aria-expanded={shown === step.id} onClick={() => setOpen(shown === step.id ? "none" : step.id)}>
                    <span className="onboard-mark" aria-hidden>
                      {step.state === "done" ? <Check size={14} /> : i + 1}
                    </span>
                    <span className="onboard-step-label">{t(`onboarding.step.${step.id}.label`)}</span>
                    <StepSummary id={step.id} progress={progress} />
                    <ChevronDown size={15} aria-hidden className="onboard-chevron" />
                  </button>
                  {shown === step.id && (
                    <div className="onboard-step-body">
                      {step.id === "ai" && <AiStep progress={progress} />}
                      {step.id === "company" && <CompanyStep progress={progress} />}
                      {step.id === "task" && <TaskStep progress={progress} />}
                      {step.id === "review" && <ReviewStep progress={progress} />}
                    </div>
                  )}
                </li>
              ))}
            </ol>
            {progress.complete && (
              <div className="onboard-finish">
                <h2>{t("onboarding.finish.title")}</h2>
                <p className="muted">{t("onboarding.finish.text")}</p>
                <div className="onboard-actions">
                  {progress.task.id && (
                    <Link className="btn btn-primary" to={`/tasks/${progress.task.id}`}>
                      <span>{t("onboarding.finish.evidence")}</span>
                    </Link>
                  )}
                  <Link className="btn btn-secondary" to="/activity">
                    <span>{t("onboarding.finish.activity")}</span>
                  </Link>
                  <Link className="btn btn-secondary" to="/tasks">
                    <span>{t("onboarding.finish.next")}</span>
                  </Link>
                </div>
              </div>
            )}
          </>
        )}
      </div>
    </Page>
  );
}

function StepSummary({ id, progress: p }: { id: StepId; progress: OnboardingProgress }) {
  const t = useT();
  let text: string | null = null;
  let tone: Tone = "ok";
  if (id === "ai" && p.ai.done) {
    text = p.ai.mockOnly ? t("onboarding.summary.mockOnly") : p.ai.apps.length > 0 ? p.ai.apps.join(", ") : plural("onboarding.summary.ready", p.ai.usableModels);
    tone = p.ai.mockOnly ? "warn" : "ok";
  } else if (id === "ai" && p.ai.accountsWithoutModels) {
    text = t("onboarding.summary.noModel");
    tone = "warn";
  } else if (id === "company" && p.company.done) text = p.company.name;
  else if (id === "task" && p.task.done) text = plural("onboarding.summary.criteria", p.task.criteria);
  else if (id === "review" && p.task.done) {
    const phase = PHASES[p.review.phase];
    text = phase.label;
    tone = phase.tone;
  }
  if (!text) return null;
  return (
    <span className="onboard-step-summary">
      <Status tone={tone}>{text}</Status>
    </span>
  );
}

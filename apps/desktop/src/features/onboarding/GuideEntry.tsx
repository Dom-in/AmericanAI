/** Ways into the getting-started guide from the rest of the app. */
import { Compass } from "lucide-react";
import type { ReactNode } from "react";
import { Link, useNavigate } from "react-router";
import { Button, Panel, Status } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { ONBOARDING_STEPS, setOnboardingDismissed, useOnboardingDismissed } from "@/lib/onboarding";
import { useOnboarding } from "./useOnboarding";
import "./onboarding.css";

/**
 * For Home: while the guide is unfinished and not hidden, show where the owner
 * is in it. First launch itself is the first-run setup (`features/first-run`),
 * which App shows in place of Home, so this card never redirects.
 */
export function HomeGuideCard() {
  const t = useT();
  const navigate = useNavigate();
  const dismissed = useOnboardingDismissed();
  const { progress } = useOnboarding();

  if (!progress || dismissed || progress.complete) return null;
  const position = ONBOARDING_STEPS.findIndex((s) => s.id === progress.current) + 1;
  const step = ONBOARDING_STEPS[position - 1];
  return (
    <Panel
      title={t("onboarding.gettingStarted")}
      className="onboard-card"
      actions={
        <>
          <Button variant="ghost" size="sm" onClick={() => setOnboardingDismissed(true)}>
            {t("onboarding.hide")}
          </Button>
          <Button variant="primary" size="sm" icon={Compass} onClick={() => navigate("/welcome")}>
            {t("onboarding.continue")}
          </Button>
        </>
      }
    >
      <p className="onboard-card-line">
        <span>{t("onboarding.card.step", { position, total: ONBOARDING_STEPS.length, label: step?.label ?? "" })}</span>
        <span className="faint">{t("onboarding.card.done", { done: progress.doneCount, total: ONBOARDING_STEPS.length })}</span>
      </p>
    </Panel>
  );
}

/** For Settings: resume a skipped guide, or open it again after finishing. */
export function GettingStartedPanel() {
  const t = useT();
  const navigate = useNavigate();
  const dismissed = useOnboardingDismissed();
  const { progress } = useOnboarding();
  const resume = () => {
    setOnboardingDismissed(false);
    navigate("/welcome");
  };
  return (
    <Panel title={t("onboarding.gettingStarted")}>
      <p className="muted settings-lead">
        {!progress
          ? t("onboarding.settings.reading")
          : progress.complete
            ? t("onboarding.settings.allDone")
            : `${t("onboarding.settings.stepsDone", { done: progress.doneCount, total: ONBOARDING_STEPS.length })}${dismissed ? ` ${t("onboarding.settings.hidden")}` : ""}`}
      </p>
      <div className="onboard-actions">
        {progress && !progress.complete && <Status tone="neutral">{t("onboarding.settings.next", { label: ONBOARDING_STEPS.find((s) => s.id === progress.current)?.label ?? "" })}</Status>}
        <Button icon={Compass} onClick={resume}>
          {progress?.complete ? t("onboarding.settings.openGuide") : t("onboarding.settings.resume")}
        </Button>
      </div>
    </Panel>
  );
}

/** A link into the guide, for empty states elsewhere. */
export function GuideLink({ children }: { children?: ReactNode }) {
  const t = useT();
  return (
    <Link to="/welcome" className="btn btn-secondary">
      <Compass size={14} aria-hidden />
      <span>{children ?? t("onboarding.guidedSetup")}</span>
    </Link>
  );
}

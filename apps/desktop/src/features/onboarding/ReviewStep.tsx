/** Onboarding step 4: watch the first task run, then review it. */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Play } from "lucide-react";
import { Link } from "react-router";
import { Button, ErrorState, Status, type Tone } from "@/components/ui";
import { api } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { localizeTable, useT } from "@/lib/i18n";
import { type OnboardingProgress, type ReviewPhase } from "@/lib/onboarding";
import { startWork } from "./WorkSteps";

// ---- step 4: watch it run, then review ----------------------------------------------------

export const PHASES: Record<ReviewPhase, { label: string; tone: Tone; text: string }> = localizeTable({
  no_task: { label: "No task yet", tone: "neutral", text: "Give an employee a task in step 3 first." },
  not_started: { label: "Not started", tone: "neutral", text: "The task is assigned but nobody has started on it." },
  running: { label: "Working", tone: "accent", text: "The employee is working. The run shows each step, the model it used and what it cost as it happens." },
  needs_you: { label: "Needs you", tone: "warn", text: "The work is paused: it is waiting for an approval, or it is blocked. Open Reviews to allow or deny what the employee asked for." },
  waiting_review: { label: "Ready for review", tone: "warn", text: "The employee says it is done. Read the result, check it against each acceptance criterion, then complete it or send it back with feedback." },
  reviewed: { label: "Reviewed", tone: "ok", text: "You reviewed the result and the task is complete. The evidence and the full activity trail stay on the task." },
  failed: { label: "Failed", tone: "danger", text: "The attempt failed. The task shows why; fix the cause (often the model or account) and start it again." },
}, "onboarding.phase", ["label", "text"]);

export function ReviewStep({ progress: p }: { progress: OnboardingProgress }) {
  const t = useT();
  const client = useQueryClient();
  const phase = PHASES[p.review.phase];
  const start = useMutation({
    mutationFn: async () => {
      if (!p.task.id) throw new Error(t("onboarding.review.noTask"));
      const view = await api.taskGet(p.task.id);
      return startWork(view.detail.task);
    },
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.tasks });
      void client.invalidateQueries({ queryKey: queryKeys.work });
    },
  });

  return (
    <div className="stack">
      <p className="onboard-note">
        <Status tone={phase.tone}>{phase.label}</Status> {phase.text}
      </p>
      {start.error && <ErrorState compact error={start.error} title={t("onboarding.review.startFailed")} />}
      {p.task.id && (
        <div className="onboard-actions">
          {(p.review.phase === "not_started" || p.review.phase === "failed") && (
            <Button variant="primary" icon={Play} onClick={() => start.mutate()} busy={start.isPending}>
              {p.review.phase === "failed" ? t("onboarding.review.tryAgain") : t("onboarding.review.start")}
            </Button>
          )}
          {p.review.phase === "waiting_review" || p.review.phase === "needs_you" ? (
            <Link className="btn btn-primary" to="/reviews">
              <span>{t("onboarding.review.openReviews")}</span>
            </Link>
          ) : null}
          <Link className="btn btn-secondary" to={`/tasks/${p.task.id}`}>
            <span>{t("onboarding.review.openTask")}</span>
          </Link>
          {p.review.runId && (
            <Link className="btn btn-secondary" to={`/agents/${p.review.runId}`}>
              <span>{t("onboarding.review.watchRun")}</span>
            </Link>
          )}
          <Link to="/activity" className="link-btn">
            {t("onboarding.review.activity")}
          </Link>
        </div>
      )}
    </div>
  );
}

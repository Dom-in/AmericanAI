/**
 * What an empty first chat shows: a short welcome written by the app (no model
 * is called) and three ways to begin, made from the owner's own words.
 * Choosing one only puts it in the message box.
 */
import { PencilLine } from "lucide-react";
import { t } from "@/lib/i18n";
import type { Starter } from "@/lib/starter";
import "./first-run.css";

export const FIRST_JOBS = ["draft", "questions", "plan"] as const;

export function jobText(job: (typeof FIRST_JOBS)[number], goal: string): string {
  const ask = t(`firstRun.job.${job}.text`);
  return goal.trim() ? `${goal.trim()}\n\n${ask}` : ask;
}

export function FirstJobs({ starter, demo, onChoose }: { starter: Starter; demo: boolean; onChoose: (text: string) => void }) {
  return (
    <section className="start-welcome" aria-label={t("firstRun.welcome.label")}>
      <p className="start-hello">{t("firstRun.welcome.hello", { name: starter.employee, title: starter.title })}</p>
      <p>{starter.goal ? t("firstRun.welcome.ready") : t("firstRun.welcome.open")}</p>
      {demo && <p className="start-note">{t("firstRun.welcome.demo")}</p>}
      <ul className="start-jobs">
        {FIRST_JOBS.map((job) => (
          <li key={job}>
            <button type="button" className="start-job" onClick={() => onChoose(jobText(job, starter.goal))}>
              <PencilLine size={16} aria-hidden />
              {t(`firstRun.job.${job}.label`)}
            </button>
          </li>
        ))}
      </ul>
      <p className="start-note">{t("firstRun.welcome.note")}</p>
    </section>
  );
}

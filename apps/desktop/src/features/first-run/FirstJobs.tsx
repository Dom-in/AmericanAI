/**
 * What an empty first chat shows: a short welcome written by the app (no model
 * is called) and three ways to begin, made from the owner's own words.
 * Choosing one only puts it in the message box. An employee made without an AI
 * says so instead, with the one button that helps.
 */
import { PencilLine, Plug } from "lucide-react";
import { Link } from "react-router";
import { t } from "@/lib/i18n";
import type { Starter } from "@/lib/starter";
import "./first-run.css";

export const FIRST_JOBS = ["draft", "questions", "plan"] as const;

export function jobText(job: (typeof FIRST_JOBS)[number], goal: string): string {
  const ask = t(`firstRun.job.${job}.text`);
  return goal.trim() ? `${goal.trim()}\n\n${ask}` : ask;
}

export function FirstJobs({ starter, onChoose }: { starter: Starter; onChoose: (text: string) => void }) {
  return (
    <section className="start-welcome" aria-label={t("firstRun.welcome.label")}>
      <p className="start-hello">{t("firstRun.welcome.hello", { name: starter.employee, title: starter.title })}</p>
      {starter.noAi ? (
        <>
          <p>{t("firstRun.welcome.noAi")}</p>
          <p>
            <Link to={`/connect-ai/${starter.employeeId}`} className="btn btn-primary">
              <Plug size={16} aria-hidden />
              <span>{t("firstRun.welcome.connect")}</span>
            </Link>
          </p>
          <p className="start-note">{t("firstRun.welcome.noAiNote")}</p>
        </>
      ) : (
        <FirstJobList starter={starter} onChoose={onChoose} />
      )}
    </section>
  );
}

function FirstJobList({ starter, onChoose }: { starter: Starter; onChoose: (text: string) => void }) {
  return (
    <>
      <p>{starter.goal ? t("firstRun.welcome.ready") : t("firstRun.welcome.open")}</p>
      {starter.demo && (
        <>
          <p className="start-note">{t("firstRun.welcome.demo")}</p>
          <p>
            <Link to={`/connect-ai/${starter.employeeId}`} className="btn btn-primary">
              <Plug size={16} aria-hidden />
              <span>{t("chat.connectReal")}</span>
            </Link>
          </p>
        </>
      )}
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
    </>
  );
}

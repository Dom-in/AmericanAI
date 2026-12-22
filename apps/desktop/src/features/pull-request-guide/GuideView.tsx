/** The checklist itself, from data. Finished steps are ticked, the first missing one is open. */
import { Check, ExternalLink } from "lucide-react";
import { useState } from "react";
import { Disclosure } from "@/components/Disclosure";
import { Button, Field, Status, cx } from "@/components/ui";
import { GitHubDialog } from "@/features/github-account/GitHubDialog";
import type { GitAccount } from "@/features/repositories/types";
import type { PullRequestGuide } from "@/lib/api-pull-request-guide";
import { useT } from "@/lib/i18n";
import { ANOTHER, WORDS, doneText, httpsUrl, stepState } from "./logic";
import { StepBody } from "./StepBody";
import "./guide.css";

export interface GuideViewProps {
  guide: PullRequestGuide;
  /** Something was done: read every step again. */
  onRefresh: () => Promise<void>;
  /** Go on with this repository, or with a new one (`ANOTHER`). */
  onFollow: (repo: string) => void;
}

export function GuideView({ guide, onRefresh, onFollow }: GuideViewProps) {
  const t = useT();
  // Here, not in its step: the step may be done, or have another problem, while the person is still reading it or away on GitHub.
  const [github, setGithub] = useState<{ check?: GitAccount; replace?: GitAccount } | null>(null);
  return (
    <div className="guide">
      {guide.repositories.length > 0 && (
        <Field label={t("prGuide.which")}>
          {(p) => (
            <select {...p} className="select" value={guide.repository ?? ANOTHER} onChange={(e) => onFollow(e.currentTarget.value)}>
              {guide.repositories.map((r) => (
                <option key={r.id} value={r.id}>
                  {r.name}
                </option>
              ))}
              <option value={ANOTHER}>{t("prGuide.another")}</option>
            </select>
          )}
        </Field>
      )}
      <Disclosure title={t("prGuide.words.title")}>
        <dl className="guide-words">
          {WORDS.map((w) => (
            <div key={w}>
              <dt>{t(`prGuide.word.${w}`)}</dt>
              <dd>{t(`prGuide.means.${w}`)}</dd>
            </div>
          ))}
        </dl>
      </Disclosure>
      {guide.stopped && (
        <div role="status">
          <Status tone="danger">{t("prGuide.stopped")}</Status>
        </div>
      )}
      {guide.pull_request && <End guide={guide} onFollow={onFollow} />}
      <ol className="guide-steps">
        {guide.steps.map((step, i) => {
          const state = stepState(step, guide.current);
          const done = state === "done" ? doneText(step, guide) : null;
          return (
            <li key={step.id} className={cx("guide-step", `is-${state}`)} aria-current={state === "current" ? "step" : undefined}>
              <span className="guide-mark" aria-hidden>
                {state === "done" ? <Check size={14} /> : i + 1}
              </span>
              <div className="guide-text">
                <h2 id={`guide-${step.id}`} tabIndex={-1}>
                  {t(`prGuide.step.${step.id}`)}
                  <span className="sr-only"> ({t(`prGuide.state.${state}`)})</span>
                </h2>
                {done && <p className="muted selectable">{done}</p>}
                {state === "current" && <StepBody key={guide.repository} step={step} guide={guide} onRefresh={onRefresh} onFollow={onFollow} onGithub={setGithub} />}
              </div>
            </li>
          );
        })}
      </ol>
      {github && (
        <GitHubDialog
          {...github}
          onClose={() => {
            setGithub(null);
            // "Check again" in it changes what is known without connecting anything.
            void onRefresh();
          }}
        />
      )}
    </div>
  );
}

/** The pull request as it is on GitHub. */
function End({ guide, onFollow }: Pick<GuideViewProps, "guide" | "onFollow">) {
  const t = useT();
  const pr = guide.pull_request!;
  const url = httpsUrl(pr.url);
  return (
    <section className="guide-end" aria-labelledby="guide-end">
      <h2 id="guide-end" tabIndex={-1}>
        {t("prGuide.end.title")}
      </h2>
      <p className="selectable">
        <strong>
          #{pr.number} {pr.title}
        </strong>
      </p>
      <Status tone={pr.state === "closed" ? "neutral" : "ok"}>{t(`prGuide.pr.${pr.state}`, { number: pr.number })}</Status>
      {pr.state === "open" && <p>{t("prGuide.end.next")}</p>}
      <div className="guide-actions">
        {url && (
          <a href={url} title={url} target="_blank" rel="noreferrer noopener" className="btn btn-primary">
            <ExternalLink size={14} aria-hidden />
            <span>{t("mergedDone.openLink")}</span>
          </a>
        )}
        <Button onClick={() => onFollow(ANOTHER)}>{t("prGuide.end.another")}</Button>
      </div>
    </section>
  );
}

/** What the checklist says about each step; pure, so every state can be tested. */
import type { GuideFor, GuideStep, PullRequestGuide } from "@/lib/api-pull-request-guide";
import { formatList, t } from "@/lib/i18n";

export const GUIDE_PATH = "/repositories/guide";
/** `?repo=new`: set up one more repository. */
export const ANOTHER = "new";

/** The words a newcomer may not know, in the order they turn up. */
export const WORDS = ["repository", "branch", "pullRequest", "project", "upToDate"] as const;

export type StepState = "done" | "current" | "later";

export const guideFor = (param: string | null): GuideFor => (!param ? "latest" : param === ANOTHER ? "another" : { repository: param });

export const stepState = (step: GuideStep, current: PullRequestGuide["current"]): StepState => (step.done ? "done" : step.id === current ? "current" : "later");

/** One line under a finished step: what it is now. */
export function doneText(step: GuideStep, guide: PullRequestGuide): string | null {
  const repo = guide.repositories.find((r) => r.id === guide.repository);
  switch (step.id) {
    case "git":
    case "company":
      return null;
    case "github": {
      const as = guide.account && t("githubAccount.connectedAs", { name: guide.account.login ?? guide.account.display_name });
      return as && guide.rights_unsure ? `${as}. ${t("prGuide.done.unsure")}` : as;
    }
    case "repository":
      return repo ? `${repo.name} · ${repo.local_path ?? ""}` : null;
    case "employee":
      return t("prGuide.done.employee", { names: formatList(guide.employees.filter((e) => !e.blocker).map((e) => e.name)) });
    case "finish":
      return guide.finish && t(guide.finish.opens_itself ? "pullRequests.line.itself" : "pullRequests.line.prepare");
    case "task":
      return guide.task?.title ?? null;
    case "pull_request":
      return guide.pull_request && t(`prGuide.pr.${guide.pull_request.state}`, { number: guide.pull_request.number });
  }
}

/** Only a web address; the text came from outside. */
export const httpsUrl = (url: string | null): string | null => (url?.startsWith("https://") ? url : null);

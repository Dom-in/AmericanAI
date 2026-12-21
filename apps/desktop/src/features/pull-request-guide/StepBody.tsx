/** The open step: why it is not done, and the one button that does it with the screens and code that exist. */
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useNavigate } from "react-router";
import { Button, ErrorState, Field, Skeleton } from "@/components/ui";
import { HelperAppCard } from "@/features/helper-apps/HelperAppCard";
import { ConnectRepoDialog } from "@/features/repositories/ConnectRepoDialog";
import { FinishChoiceField, saveFinishChoice } from "@/features/repositories/FinishChoice";
import { suggestClonePath, validateClonePath } from "@/features/repositories/logic";
import { PullRequestsBody } from "@/features/repositories/PullRequests";
import { RepoCompanyForm } from "@/features/repositories/RepoCompany";
import type { GitAccount } from "@/features/repositories/types";
import { githubApi } from "@/lib/api-github-account";
import type { GuideRepository, GuideStep, PullRequestGuide } from "@/lib/api-pull-request-guide";
import { repositoriesApi } from "@/lib/api-repositories";
import { workPlaceApi } from "@/lib/api-work-place";
import { formatList, useT } from "@/lib/i18n";
import { EmployeeStep } from "./EmployeeStep";
import { GoTo, Step } from "./Step";
import { TaskStep } from "./TaskStep";
import { useAct } from "./useAct";

/** Where new copies go unless the owner says otherwise. */
const CLONE_BASE = "C:\\Code";

export interface StepProps {
  step: GuideStep;
  guide: PullRequestGuide;
  onRefresh: () => Promise<void>;
  onFollow: (repo: string) => void;
  /** Connect GitHub, look at what an account may do, or give it a new token. */
  onGithub: (dialog: { check?: GitAccount; replace?: GitAccount }) => void;
}

export function StepBody({ step, guide, onRefresh, onFollow, onGithub }: StepProps) {
  const t = useT();
  const navigate = useNavigate();
  const repo = guide.repositories.find((r) => r.id === guide.repository);
  if (step.id === "git")
    return (
      <Step why={t("prGuide.why.git_missing")}>
        <HelperAppCard appId="git" onReady={() => void onRefresh()} />
      </Step>
    );
  if (step.id === "github") return <GithubStep step={step} guide={guide} onGithub={onGithub} />;
  if (!repo) return <ConnectStep onRefresh={onRefresh} onFollow={onFollow} />;
  switch (step.id) {
    case "repository":
      return <DownloadStep step={step} repo={repo} onRefresh={onRefresh} />;
    case "company":
      return step.problem === "no_company" ? (
        <Step why={t("prGuide.why.no_company")}>
          <GoTo to="/companies/new">{t("prGuide.do.company")}</GoTo>
        </Step>
      ) : (
        <CompanyStep repo={repo} onRefresh={onRefresh} />
      );
    case "employee":
      return <EmployeeStep step={step} guide={guide} repo={repo} onRefresh={onRefresh} />;
    case "finish":
      return <FinishStep repo={repo} onRefresh={onRefresh} />;
    case "task":
      return <TaskStep step={step} guide={guide} repo={repo} onRefresh={onRefresh} />;
    case "pull_request":
      return guide.prepared ? (
        <Step why={t(step.problem === "refused" ? "prGuide.why.refused" : "prGuide.why.ready_to_open")}>
          <PullRequestsBody api={repositoriesApi} all={[guide.prepared]} onSettled={() => void onRefresh()} onOpenTask={(id) => void navigate(`/tasks/${id}`)} />
        </Step>
      ) : null;
  }
}

function GithubStep({ step, guide, onGithub }: Pick<StepProps, "step" | "guide" | "onGithub">) {
  const t = useT();
  const { account } = guide;
  const refused = step.problem === "token_refused";
  const missing = formatList(guide.missing_rights.map((r) => t(`githubAccount.right.${r}`)));
  return (
    <Step why={t(`prGuide.why.${step.problem ?? "not_connected"}`, { rights: missing })}>
      <div className="guide-actions">
        {!account && (
          <Button variant="primary" onClick={() => onGithub({})}>
            {t("githubAccount.connect")}
          </Button>
        )}
        {account && refused && (
          <Button variant="primary" onClick={() => onGithub({ replace: account })}>
            {t("githubAccount.replace")}
          </Button>
        )}
        {account && (
          <Button variant={refused ? "secondary" : "primary"} onClick={() => onGithub({ check: account })}>
            {t("githubAccount.check")}
          </Button>
        )}
      </div>
    </Step>
  );
}

function ConnectStep({ onRefresh, onFollow }: Pick<StepProps, "onRefresh" | "onFollow">) {
  const t = useT();
  const [open, setOpen] = useState(false);
  return (
    <Step why={t("prGuide.why.no_repository")}>
      <div className="guide-actions">
        <Button variant="primary" onClick={() => setOpen(true)}>
          {t("repositories.connect.title")}
        </Button>
      </div>
      <ConnectRepoDialog
        api={repositoriesApi}
        open={open}
        reachable={githubApi.repositories}
        cloneBase={CLONE_BASE}
        onClose={() => setOpen(false)}
        onConnected={(repo) => {
          setOpen(false);
          onFollow(repo.id);
          void onRefresh();
        }}
      />
    </Step>
  );
}

function DownloadStep({ step, repo, onRefresh }: { step: GuideStep; repo: GuideRepository; onRefresh: () => Promise<void> }) {
  const t = useT();
  const act = useAct(onRefresh);
  const [path, setPath] = useState(repo.local_path ?? suggestClonePath(CLONE_BASE, repo.name.split("/").pop() ?? repo.name));
  const wrong = path ? validateClonePath(path) : null;
  return (
    <Step why={t(step.problem === "folder_gone" ? "prGuide.why.folder_gone" : "prGuide.why.not_downloaded", { folder: repo.local_path ?? "" })}>
      <form
        className="guide-form"
        onSubmit={(e) => {
          e.preventDefault();
          if (path && !wrong) act.run(() => workPlaceApi.download(repo.id, path.trim()));
        }}
      >
        <Field label={t("repositories.connect.cloneInto")} error={wrong}>
          {(p) => <input {...p} className="input mono" value={path} spellCheck={false} onChange={(e) => setPath(e.currentTarget.value)} />}
        </Field>
        <div className="guide-actions">
          <Button variant="primary" type="submit" busy={act.busy} disabled={!path || Boolean(wrong)}>
            {t("tasks.place.download", { name: repo.name })}
          </Button>
        </div>
      </form>
      {act.problem}
    </Step>
  );
}

function CompanyStep({ repo, onRefresh }: { repo: GuideRepository; onRefresh: () => Promise<void> }) {
  const t = useT();
  const data = useQuery({
    queryKey: ["pull-request-guide", "company", repo.id],
    queryFn: async () => {
      const [views, companies] = await Promise.all([repositoriesApi.listRepositories(), repositoriesApi.listCompanies()]);
      return { view: views.find((v) => v.repository_id === repo.id) ?? null, companies };
    },
    staleTime: 0,
  });
  return (
    <Step why={t("prGuide.why.no_company_chosen")}>
      {data.isPending && <Skeleton lines={2} />}
      {data.error && <ErrorState compact error={data.error} title={t("repositories.company.loadFailed")} onRetry={() => void data.refetch()} />}
      {data.data?.view && <RepoCompanyForm api={repositoriesApi} view={data.data.view} companies={data.data.companies} onSaved={() => void onRefresh()} />}
    </Step>
  );
}

function FinishStep({ repo, onRefresh }: { repo: GuideRepository; onRefresh: () => Promise<void> }) {
  const t = useT();
  // Preparing leaves everything that reaches GitHub to a person: that one is picked.
  const [itself, setItself] = useState(false);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    if (await saveFinishChoice(repositoriesApi, repo.id, itself, t)) await onRefresh();
    setBusy(false);
  };
  return (
    <Step why={t("prGuide.why.not_chosen")}>
      <FinishChoiceField value={itself} onChange={setItself} branch={repo.work_branch} disabled={busy} />
      <div className="guide-actions">
        <Button variant="primary" busy={busy} onClick={() => void save()}>
          {t("common.save")}
        </Button>
      </div>
    </Step>
  );
}

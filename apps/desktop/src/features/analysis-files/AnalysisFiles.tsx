/**
 * On a task's page, for employees whose job waits for the owner's go-ahead
 * (Reverse Engineer, Security Auditor): which files they may analyse, why,
 * and a way to take it back. One clear act per task; the list of files is
 * shown before anything is copied or read.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { FileSearch, Plus } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, ErrorState, Panel } from "@/components/ui";
import { EMPTY_PURPOSE, PURPOSE_LABEL, purposeProblems, toStatedPurpose, type PurposeDraft } from "@/features/hire-from-profile/logic";
import { PurposeForm } from "@/features/hire-from-profile/ProfileViews";
import "@/features/hire-from-profile/hire-from-profile.css";
import type { EmployeeSummary, Task } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatBytes, formatRelative } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { analysisApi, type AnalysisAuthorisation, type AnalysisGoAhead, type PickedFile } from "./api";

export const shortName = (path: string) => path.split("/").pop() ?? path;

export function AnalysisFiles({ task, assignee, open }: { task: Task; assignee: EmployeeSummary | null; open: boolean }) {
  const t = useT();
  const client = useQueryClient();
  const key = [...queryKeys.tasks, "analysis-files", task.id, task.assignee];
  const state = useQuery({ queryKey: key, queryFn: () => analysisApi.goAhead(task.id), enabled: assignee !== null });
  const refresh = () => {
    void client.invalidateQueries({ queryKey: queryKeys.tasks });
    void client.invalidateQueries({ queryKey: queryKeys.org });
  };
  if (state.error) return <ErrorState compact error={state.error} title={t("analysisFiles.loadFailed")} onRetry={() => void state.refetch()} />;
  if (!assignee || !state.data || (!state.data.needed && !state.data.authorisation)) return null;
  if (!open && !state.data.authorisation) return null;
  return (
    <AnalysisFilesPanel
      key={task.id}
      name={assignee.name}
      state={state.data}
      open={open}
      onPick={() => analysisApi.pick(task.id)}
      onAllow={async (purpose) => {
        await analysisApi.allow(task.company, task.id, purpose);
        refresh();
      }}
      onWithdraw={async () => {
        await analysisApi.withdraw(task.company, task.id);
        toast("success", t("analysisFiles.withdrawn"));
        refresh();
      }}
    />
  );
}

interface PanelProps {
  name: string;
  state: AnalysisGoAhead;
  /** The task is not finished: files may be added. */
  open: boolean;
  /** Already chosen (tests). */
  initialPicked?: PickedFile[];
  onPick: () => Promise<PickedFile[] | null>;
  onAllow: (purpose: NonNullable<ReturnType<typeof toStatedPurpose>>) => Promise<void>;
  onWithdraw: () => Promise<void>;
}

/** Exported for tests. */
export function AnalysisFilesPanel({ name, state, open, initialPicked, onPick, onAllow, onWithdraw }: PanelProps) {
  const t = useT();
  const given = state.authorisation;
  const [picked, setPicked] = useState<PickedFile[] | null>(initialPicked ?? null);
  const [purpose, setPurpose] = useState<PurposeDraft>(() => (given ? { purpose: given.purpose, statement: given.statement, rights_confirmed: false } : EMPTY_PURPOSE));
  const [tried, setTried] = useState(false);
  const [asking, setAsking] = useState(false);

  const pick = useMutation({ mutationFn: onPick, onSuccess: (files) => files && setPicked(files) });
  const allow = useMutation({
    mutationFn: onAllow,
    onSuccess: () => {
      setPicked(null);
      setTried(false);
      // The next files need their own confirmation.
      setPurpose((p) => ({ ...p, rights_confirmed: false }));
    },
  });
  const withdraw = useMutation({ mutationFn: onWithdraw, onSettled: () => setAsking(false), onSuccess: () => setPurpose(EMPTY_PURPOSE) });

  const submit = () => {
    setTried(true);
    const stated = purposeProblems(purpose).length === 0 ? toStatedPurpose(purpose) : null;
    if (stated) allow.mutate(stated);
  };

  return (
    <Panel title={given ? t("analysisFiles.allowed", { name }) : t("analysisFiles.title")}>
      <div className="stack">
        {given ? <Given auth={given} /> : <p>{t("analysisFiles.intro", { name })}</p>}
        {pick.error && <ErrorState compact error={pick.error} title={t("analysisFiles.pickFailed")} />}
        {picked && picked.length > 0 && (
          <>
            <div>
              <strong>{t("analysisFiles.picked")}</strong>
              <ul className="plain-list">
                {picked.map((f, i) => (
                  <li key={i} className="selectable">
                    {f.name} <span className="faint num">{formatBytes(f.bytes)}</span>
                  </li>
                ))}
              </ul>
            </div>
            <PurposeForm value={purpose} onChange={setPurpose} showProblems={tried} />
            {state.switches_on_tools && <p className="muted">{t("analysisFiles.switchesOn", { name })}</p>}
            <p className="muted">{t("analysisFiles.copied")}</p>
            {allow.error && <ErrorState compact error={allow.error} title={t("analysisFiles.allowFailed")} />}
          </>
        )}
        {withdraw.error && <ErrorState compact error={withdraw.error} title={t("analysisFiles.withdrawFailed")} />}
        <div className="row-actions">
          {picked && picked.length > 0 && (
            <Button variant="primary" onClick={submit} busy={allow.isPending}>
              {t("analysisFiles.allow")}
            </Button>
          )}
          {open && (
            <Button variant={given || picked ? "secondary" : "primary"} icon={given ? Plus : FileSearch} onClick={() => pick.mutate()} busy={pick.isPending}>
              {given ? t("analysisFiles.chooseMore") : t("analysisFiles.choose")}
            </Button>
          )}
          {given && (
            <Button variant="danger-quiet" onClick={() => setAsking(true)}>
              {t("analysisFiles.withdraw")}
            </Button>
          )}
        </div>
      </div>
      <ConfirmDialog open={asking} onClose={() => setAsking(false)} onConfirm={() => withdraw.mutate()} title={t("analysisFiles.withdrawTitle")} confirmLabel={t("analysisFiles.withdraw")} danger busy={withdraw.isPending}>
        <p>{t("analysisFiles.withdrawBody", { name })}</p>
      </ConfirmDialog>
    </Panel>
  );
}

function Given({ auth }: { auth: AnalysisAuthorisation }) {
  const t = useT();
  return (
    <>
      <dl className="dl">
        <dt>{t("analysisFiles.filesRow")}</dt>
        <dd>
          <ul className="plain-list">
            {auth.files.map((f) => (
              <li key={f} className="selectable" title={f}>
                {shortName(f)}
              </li>
            ))}
          </ul>
        </dd>
        <dt>{t("analysisFiles.purposeRow")}</dt>
        <dd className="selectable">
          {PURPOSE_LABEL[auth.purpose]}. {auth.statement}
        </dd>
      </dl>
      <p className="faint">{t("analysisFiles.given", { when: formatRelative(auth.recorded_at) })}</p>
    </>
  );
}

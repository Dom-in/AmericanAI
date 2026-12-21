import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CalendarClock, Eye, GitBranch, History, LayoutTemplate, MessageCircleQuestion, MoreHorizontal, Play, Plus, RefreshCw, Trash2, Zap } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, IconButton, Page, Segmented, Skeleton, Switch } from "@/components/ui";
import { useUsesCode } from "@/app/navNeeds";
import { GitHubTriggerDialog } from "@/features/github-triggers/GitHubTriggerDialog";
import { GitHubTriggerStatus } from "@/features/github-triggers/GitHubTriggerStatus";
import { automationsApi, type AutomationHealth, type AutomationView } from "@/lib/api-automations";
import { runCountsText } from "@/lib/automations";
import { backendText } from "@/lib/backendText";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAutomationHealth, useAutomations, useEmergencyStop } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { askableSteps, questionBefore, stepLabel } from "./ask";
import { AskStepDialog } from "./AskStepDialog";
import { healthLine } from "./health";
import { HeldRuns } from "./HeldRuns";
import { RunHistory } from "./RunHistory";
import { ScheduleCalendar } from "./ScheduleCalendar";
import { HookDialog } from "./HookDialog";
import { PlainScheduleDialog } from "./PlainScheduleDialog";
import { RunOptionsDialog } from "./RunOptionsDialog";
import { StartDialog, type StartWay } from "./StartDialog";
import { TemplateDialog } from "./TemplateDialog";
import { checkLines, modelLine } from "./work-options";
import { WorkOptionsDialog } from "./WorkOptions";
import "../records/records.css";

export function AutomationsPage() {
  const list = useAutomations();
  const health = useAutomationHealth();
  const healthOf = new Map((health.data?.automations ?? []).map((h) => [h.workflow_id, h]));
  const stop = useEmergencyStop();
  const client = useQueryClient();
  const [choosing, setChoosing] = useState(false);
  const [creating, setCreating] = useState(false);
  const [describing, setDescribing] = useState(false);
  const [hooking, setHooking] = useState(false);
  const [fromGitHub, setFromGitHub] = useState(false);
  const [history, setHistory] = useState<AutomationView | null>(null);
  const code = useUsesCode();
  const [tab, setTab] = useState<"list" | "calendar">("list");

  // Every way to make an automation is one line here, so the page keeps a single button.
  const ways: StartWay[] = [
    { key: "schedule", icon: CalendarClock, title: t("records.auto.start.schedule"), hint: t("records.auto.start.scheduleHint"), open: () => setDescribing(true) },
    { key: "starter", icon: LayoutTemplate, title: t("records.auto.start.starter"), hint: t("records.auto.start.starterHint"), open: () => setCreating(true) },
    { key: "event", icon: Zap, title: t("records.auto.start.event"), hint: t("records.auto.start.eventHint"), open: () => setHooking(true) },
    // GitHub is an app people add when they want it: offered once there is code to watch.
    ...(code ? [{ key: "github", icon: GitBranch, title: t("records.auto.start.github"), hint: t("records.auto.start.githubHint"), open: () => setFromGitHub(true) }] : []),
  ];

  return (
    <Page
      wide
      title={t("automations.title")}
      description={t("records.auto.intro")}
      actions={
        <>
          <IconButton icon={RefreshCw} label={t("automations.refresh")} onClick={() => void client.invalidateQueries({ queryKey: queryKeys.automations })} />
          {/* The empty list has this button itself: one next step, not two. */}
          {list.data?.length !== 0 && (
            <Button variant="primary" icon={Plus} onClick={() => setChoosing(true)}>
              {t("records.auto.new")}
            </Button>
          )}
        </>
      }
    >
      {stop.data?.engaged && <ErrorState compact error={new Error(t("automations.stopEngaged"))} title={t("automations.halted")} />}
      <HeldRuns />
      <div className="automations-tabs">
        <Segmented
          label={t("scheduleCalendar.show")}
          value={tab}
          onChange={setTab}
          options={[
            { value: "list", label: t("scheduleCalendar.listTab") },
            { value: "calendar", label: t("scheduleCalendar.calendarTab") },
          ]}
        />
      </div>
      {tab === "calendar" && <ScheduleCalendar />}
      {tab === "list" && (
      <>
        {list.error && <ErrorState compact error={list.error} title={t("automations.loadFailed")} onRetry={() => void list.refetch()} />}
        {list.isPending && <Skeleton lines={3} />}
        {list.data && list.data.length === 0 && (
          <EmptyState title={t("automations.none")} actions={<Button variant="primary" icon={Plus} onClick={() => setChoosing(true)}>{t("records.auto.new")}</Button>}>
            <p>{t("records.auto.emptyBody")}</p>
          </EmptyState>
        )}
        {list.data && list.data.length > 0 && health.error && <ErrorState compact error={health.error} title={t("automations.healthLoadFailed")} onRetry={() => void health.refetch()} />}
        {list.data && list.data.length > 0 && (
          <ul className="rec-card">
            {list.data.map((a) => (
              <AutomationRow key={a.workflow.id} view={a} health={healthOf.get(a.workflow.id)} onHistory={() => setHistory(a)} />
            ))}
          </ul>
        )}
      </>
      )}
      <RunHistory workflowId={history?.workflow.id ?? null} workflowName={history?.workflow.name ?? null} onShowAll={() => setHistory(null)} />
      <StartDialog open={choosing} ways={ways} onClose={() => setChoosing(false)} />
      <PlainScheduleDialog open={describing} onClose={() => setDescribing(false)} />
      <TemplateDialog open={creating} onClose={() => setCreating(false)} />
      <HookDialog open={hooking} code={code} onClose={() => setHooking(false)} />
      <GitHubTriggerDialog open={fromGitHub} onClose={() => setFromGitHub(false)} />
    </Page>
  );
}

export function AutomationRow({ view, health, onHistory }: { view: AutomationView; health?: AutomationHealth; onHistory: () => void }) {
  const client = useQueryClient();
  const wf = view.workflow;
  const [more, setMore] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [timing, setTiming] = useState(false);
  const [asking, setAsking] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const after = view.run_after;
  const askable = askableSteps(wf);
  const asksBefore = askable.filter((s) => questionBefore(wf, s.id)).map(stepLabel);
  const runnable = view.availability.unavailable.length === 0;
  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.automations });

  const toggle = useMutation({
    mutationFn: (enabled: boolean) => automationsApi.setEnabled(wf.id, enabled),
    onSuccess: (w) => {
      refresh();
      toast("success", w.enabled ? t("automations.isOn", { name: w.name }) : t("automations.isOff", { name: w.name }));
    },
    onError: (err) => toast("error", t("automations.notChanged"), err.message),
  });
  const run = useMutation({
    mutationFn: () => automationsApi.runNow(wf.id),
    onSuccess: (outcome) => {
      refresh();
      if (outcome.run) toast("success", t("automations.started", { name: wf.name }), t("automations.startedBody"));
      else toast("info", t("automations.noRunStarted"), outcome.skipped ?? undefined);
    },
    onError: (err) => toast("error", t("automations.didNotRun"), err.message),
  });
  const remove = useMutation({
    mutationFn: () => automationsApi.remove(wf.id),
    onSuccess: () => {
      refresh();
      setDeleting(false);
      toast("success", t("automations.deleted", { name: wf.name }));
    },
    onError: (err) => {
      setDeleting(false);
      toast("error", t("automations.notDeleted"), err.message);
    },
  });

  const counts = runCountsText(view.stats);
  const line = healthLine(health);
  // The check line above already says it.
  const saidAbove = view.check?.last?.result === "failed" && !!line?.reason?.startsWith("pre-check failed");
  const extra = [...(view.check ? checkLines(view.check) : []), ...(view.model ? [modelLine(view.model)] : [])];
  return (
    <li className="rec-row rec-row-plain">
      <div className="rec-text">
        <span className="rec-title">
          <strong>{wf.name}</strong>
          {line?.failingRepeatedly && (
            <Badge tone="danger" title={t("automations.failingRepeatedlyHint", { count: line.streak })}>
              {t("automations.failingRepeatedly")}
            </Badge>
          )}
        </span>
        <span className="rec-meta">
          {after?.state !== "deleted" && <span>{after ? t("automationTiming.runsAfter", { name: after.name ?? "" }) : view.trigger}</span>}
          {after?.state === "deleted" && <span className="tone-warn">{t("automationTiming.sourceDeleted")}</span>}
          {after?.state === "off" && <span className="tone-warn">{t("automationTiming.sourceOff")}</span>}
          {view.next_run_at && <span>{t("automations.next", { time: formatDateTime(view.next_run_at) })}</span>}
          <span>{view.company_name ?? t("automations.noCompany")}</span>
        </span>
        <span className="rec-meta">
          <span>{counts ?? t("automations.neverRan")}</span>
          {view.stats.last_run_at && <span>{t("automations.last", { time: formatRelative(view.stats.last_run_at) })}</span>}
          {!after && view.availability.trigger_note && <span>{view.availability.trigger_note}</span>}
          {asksBefore.length > 0 && <span>{t("automationAsk.asksBefore", { steps: asksBefore.join(", ") })}</span>}
        </span>
        {extra.length > 0 && (
          <span className="rec-meta">
            {extra.map((l) => (
              <span key={l.text} className={l.warn ? "tone-warn" : undefined} title={l.detail}>
                {l.text}
              </span>
            ))}
          </span>
        )}
        {line && (
          <span className="rec-meta">
            {line.lastSuccessAt && <span>{t("automations.lastWorked", { time: formatRelative(line.lastSuccessAt) })}</span>}
            {line.lastFailureAt && !saidAbove && (
              <span className={line.streak > 0 ? "tone-warn" : undefined}>
                {line.reason ? t("automations.lastFailed", { time: formatRelative(line.lastFailureAt), reason: backendText(line.reason).text }) : t("automations.lastFailedNoReason", { time: formatRelative(line.lastFailureAt) })}
              </span>
            )}
          </span>
        )}
        {view.availability.unavailable.map((u) => (
          <span key={u.step} className="tone-warn">
            {u.step}: {u.reason}
          </span>
        ))}
        <GitHubTriggerStatus workflowId={wf.id} enabled={wf.enabled} />
      </div>
      <span className="row-actions">
        <Switch label={t("automations.switchOn", { name: wf.name })} compact checked={wf.enabled} disabled={toggle.isPending || (!wf.enabled && !runnable)} onChange={(on) => toggle.mutate(on)} />
        <Button icon={Play} busy={run.isPending} disabled={!runnable || !wf.enabled} onClick={() => run.mutate()} title={wf.enabled ? undefined : t("automations.switchOnFirst")}>
          {t("automations.runNow")}
        </Button>
        <IconButton icon={MoreHorizontal} label={t("records.auto.more", { name: wf.name })} aria-expanded={more} onClick={() => setMore((m) => !m)} />
      </span>
      {more && (
        <span className="rec-more">
          <Button variant="ghost" icon={CalendarClock} onClick={() => setTiming(true)}>
            {t("automationTiming.open")}
          </Button>
          {(view.can_check || view.check || view.can_choose_model || view.model) && (
            <Button variant="ghost" icon={Eye} onClick={() => setChoosing(true)}>
              {t("automationCheck.open")}
            </Button>
          )}
          {askable.length > 0 && (
            <Button variant="ghost" icon={MessageCircleQuestion} onClick={() => setAsking(true)}>
              {t("automationAsk.open")}
            </Button>
          )}
          <Button variant="ghost" icon={History} onClick={onHistory}>
            {t("automations.showRuns")}
          </Button>
          <Button variant="danger-quiet" icon={Trash2} onClick={() => setDeleting(true)}>
            {t("automations.deleteAutomation")}
          </Button>
        </span>
      )}
      {timing && <RunOptionsDialog view={view} onClose={() => setTiming(false)} />}
      {choosing && <WorkOptionsDialog view={view} onClose={() => setChoosing(false)} />}
      {asking && <AskStepDialog workflow={wf} onClose={() => setAsking(false)} />}
      <ConfirmDialog open={deleting} onClose={() => setDeleting(false)} onConfirm={() => remove.mutate()} title={t("automations.deleteTitle", { name: wf.name })} confirmLabel={t("automations.deleteAutomation")} danger busy={remove.isPending}>
        <p>{t("automations.deleteBody")}</p>
      </ConfirmDialog>
    </li>
  );
}

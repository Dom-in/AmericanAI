import { useMutation, useQueryClient } from "@tanstack/react-query";
import { History, LayoutTemplate, MoreHorizontal, Play, Plus, RefreshCw, Trash2, Zap } from "lucide-react";
import { useState } from "react";
import { ConfirmDialog } from "@/components/Dialog";
import { Button, EmptyState, ErrorState, IconButton, Page, Segmented, Skeleton, Switch } from "@/components/ui";
import { automationsApi, type AutomationView } from "@/lib/api-automations";
import { runCountsText } from "@/lib/automations";
import { queryKeys } from "@/lib/events";
import { formatDateTime, formatRelative } from "@/lib/format";
import { useAutomations, useEmergencyStop } from "@/lib/queries";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { HeldRuns } from "./HeldRuns";
import { RunHistory } from "./RunHistory";
import { ScheduleCalendar } from "./ScheduleCalendar";
import { HookDialog } from "./HookDialog";
import { StartDialog, type StartWay } from "./StartDialog";
import { TemplateDialog } from "./TemplateDialog";
import "../records/records.css";

export function AutomationsPage() {
  const list = useAutomations();
  const stop = useEmergencyStop();
  const client = useQueryClient();
  const [choosing, setChoosing] = useState(false);
  const [creating, setCreating] = useState(false);
  const [hooking, setHooking] = useState(false);
  const [history, setHistory] = useState<AutomationView | null>(null);
  const [tab, setTab] = useState<"list" | "calendar">("list");

  // Every way to make an automation is one line here, so the page keeps a single button.
  const ways: StartWay[] = [
    { key: "starter", icon: LayoutTemplate, title: t("records.auto.start.starter"), hint: t("records.auto.start.starterHint"), open: () => setCreating(true) },
    { key: "event", icon: Zap, title: t("records.auto.start.event"), hint: t("records.auto.start.eventHint"), open: () => setHooking(true) },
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
        {list.data && list.data.length > 0 && (
          <ul className="rec-card">
            {list.data.map((a) => (
              <AutomationRow key={a.workflow.id} view={a} onHistory={() => setHistory(a)} />
            ))}
          </ul>
        )}
      </>
      )}
      <RunHistory workflowId={history?.workflow.id ?? null} workflowName={history?.workflow.name ?? null} onShowAll={() => setHistory(null)} />
      <StartDialog open={choosing} ways={ways} onClose={() => setChoosing(false)} />
      <TemplateDialog open={creating} onClose={() => setCreating(false)} />
      <HookDialog open={hooking} onClose={() => setHooking(false)} />
    </Page>
  );
}

export function AutomationRow({ view, onHistory }: { view: AutomationView; onHistory: () => void }) {
  const client = useQueryClient();
  const wf = view.workflow;
  const [more, setMore] = useState(false);
  const [deleting, setDeleting] = useState(false);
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
  return (
    <li className="rec-row rec-row-plain">
      <div className="rec-text">
        <span className="rec-title">
          <strong>{wf.name}</strong>
        </span>
        <span className="rec-meta">
          <span>{view.trigger}</span>
          {view.next_run_at && <span>{t("automations.next", { time: formatDateTime(view.next_run_at) })}</span>}
          <span>{view.company_name ?? t("automations.noCompany")}</span>
        </span>
        <span className="rec-meta">
          <span>{counts ?? t("automations.neverRan")}</span>
          {view.stats.last_run_at && <span>{t("automations.last", { time: formatRelative(view.stats.last_run_at) })}</span>}
          {view.availability.trigger_note && <span>{view.availability.trigger_note}</span>}
        </span>
        {view.availability.unavailable.map((u) => (
          <span key={u.step} className="tone-warn">
            {u.step}: {u.reason}
          </span>
        ))}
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
          <Button variant="ghost" icon={History} onClick={onHistory}>
            {t("automations.showRuns")}
          </Button>
          <Button variant="danger-quiet" icon={Trash2} onClick={() => setDeleting(true)}>
            {t("automations.deleteAutomation")}
          </Button>
        </span>
      )}
      <ConfirmDialog open={deleting} onClose={() => setDeleting(false)} onConfirm={() => remove.mutate()} title={t("automations.deleteTitle", { name: wf.name })} confirmLabel={t("automations.deleteAutomation")} danger busy={remove.isPending}>
        <p>{t("automations.deleteBody")}</p>
      </ConfirmDialog>
    </li>
  );
}

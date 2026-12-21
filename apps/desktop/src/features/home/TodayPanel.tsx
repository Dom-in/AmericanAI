import { useMutation, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, PanelRightClose, PanelRightOpen } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { AgentStatusMark } from "@/components/work";
import { Button, ErrorState, IconButton, Skeleton, cx } from "@/components/ui";
import { api } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useBriefing, useTasksDoneSince } from "@/lib/queries";
import { NEED_LABEL, needsYou, startOfToday } from "@/lib/today";
import { splitWork } from "@/lib/work";
import { toast } from "@/lib/toast";
import { t as tt } from "@/lib/i18n";
import { taskTitle } from "@/lib/backendText";

const OPEN_KEY = "aai.today.open";

function readOpen(): boolean {
  try {
    return window.localStorage.getItem(OPEN_KEY) !== "0";
  } catch {
    return true;
  }
}

/** Collapsible right-hand panel: what needs you, what is moving, what was finished today. */
export function TodayPanel() {
  const [open, setOpen] = useState(readOpen);
  const briefing = useBriefing();
  const toggle = () => {
    const next = !open;
    setOpen(next);
    try {
      window.localStorage.setItem(OPEN_KEY, next ? "1" : "0");
    } catch {
      // Storage unavailable: the choice lasts until the window closes.
    }
  };
  const needs = briefing.data ? needsYou(briefing.data) : [];

  if (!open)
    return (
      <aside className="today today-closed" aria-label={tt("home.today")}>
        <IconButton icon={PanelRightOpen} label={tt("home.showToday")} onClick={toggle} />
        {needs.length > 0 && (
          <span className="today-count" title={tt("home.itemsWaiting", { count: needs.length })}>
            {needs.length}
          </span>
        )}
      </aside>
    );

  return (
    <aside className="today" aria-label={tt("home.today")}>
      <header className="today-head">
        <h2>{tt("home.today")}</h2>
        <IconButton icon={PanelRightClose} label={tt("home.hideToday")} onClick={toggle} />
      </header>
      <div className="today-body">
        <TodayBody />
      </div>
    </aside>
  );
}

function TodayBody() {
  const client = useQueryClient();
  const briefing = useBriefing();
  const since = startOfToday();
  const done = useTasksDoneSince(since);
  const dismiss = useMutation({
    mutationFn: (taskId: string) => api.workDismissError(taskId),
    onSuccess: () => void client.invalidateQueries({ queryKey: queryKeys.work }),
    onError: (e) => toast("error", tt("home.dismissFailed"), e.message),
  });

  if (briefing.error) return <ErrorState compact error={briefing.error} title={tt("home.todayLoadFailed")} onRetry={() => void briefing.refetch()} />;
  const b = briefing.data;
  if (!b) return <Skeleton lines={4} />;
  if (b.companies.length === 0)
    return (
      <p className="today-empty">
        {tt("home.noCompanyYet")} <Link to="/companies?new=1">{tt("ui.createCompany")}</Link>
        {tt("home.noCompanyYetRest")}
      </p>
    );
  const needs = needsYou(b);
  const { working } = splitWork(b);

  return (
    <>
      <section className="today-section" aria-label={tt("home.needsYou")}>
        <h3>
          {tt("home.needsYou")} {needs.length > 0 && <span className="num">· {needs.length}</span>}
        </h3>
        {needs.length === 0 ? (
          <p className="today-empty today-clear">
            <CheckCircle2 size={14} aria-hidden /> {tt("home.nothingWaiting")}
          </p>
        ) : (
          <ul className="today-list">
            {needs.map((n) => (
              <li key={n.key} className={cx("today-item", `today-${n.kind}`)}>
                <Link to={n.to} className="today-link">
                  <span className="today-kind">{NEED_LABEL[n.kind]}</span>
                  <span className="truncate">{n.title}</span>
                  {n.detail && <small className="truncate">{n.detail}</small>}
                </Link>
                {n.dismissTask && (
                  <Button size="sm" variant="ghost" onClick={() => dismiss.mutate(n.dismissTask as string)}>
                    {tt("ui.dismiss")}
                  </Button>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="today-section" aria-label={tt("home.inProgress")}>
        <h3>
          {tt("home.inProgress")} <span className="num">· {working.length}</span>
        </h3>
        {working.length === 0 ? (
          <p className="today-empty">{tt("home.nobodyWorking")}</p>
        ) : (
          <ul className="today-list">
            {working.map((r) => (
              <li key={r.id} className="today-item">
                <Link to={`/agents/${r.id}`} className="today-link">
                  <span className="truncate">{taskTitle(r.task_title) ?? tt("ui.noTask")}</span>
                  <small className="today-run">
                    <span className="truncate">{r.employee_name}</span>
                    <AgentStatusMark status={r.status} />
                  </small>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </section>

      <section className="today-section" aria-label={tt("home.doneToday")}>
        <h3>
          {tt("home.doneToday")} {done.data && <span className="num">· {done.data.length}</span>}
        </h3>
        {done.error ? (
          <ErrorState compact error={done.error} title={tt("home.doneLoadFailed")} onRetry={() => void done.refetch()} />
        ) : !done.data ? (
          <Skeleton lines={2} />
        ) : done.data.length === 0 ? (
          <p className="today-empty">{tt("home.noneDoneToday")}</p>
        ) : (
          <ul className="today-list">
            {done.data.map((t) => (
              <li key={t.id} className="today-item">
                <Link to={`/tasks/${t.id}`} className="today-link">
                  <span className="truncate">{taskTitle(t.title)}</span>
                  <small className="truncate">
                    {[t.assignee_name, t.company_name].filter(Boolean).join(" · ")} · {formatRelative(t.updated_at)}
                  </small>
                </Link>
              </li>
            ))}
          </ul>
        )}
      </section>
    </>
  );
}

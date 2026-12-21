import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Bell } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router";
import { Button, EmptyState, ErrorState, Skeleton, StatusDot, cx } from "@/components/ui";
import { api, type AppNotification } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useCompanies, useNotifications, useUnreadNotifications } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { t, useT } from "@/lib/i18n";
import { backendLine } from "@/lib/backendText";

/**
 * How the backend titles an automation's question (aai-comms `mapping.rs`, fixed by a test there).
 * Its entities name no automation, and a question is answered on the Automations page.
 */
const AUTOMATION_QUESTION = "Automation needs your answer";

/** Where a notification leads: where approvals are decided, else the thing it is about. */
export function notificationTarget(n: Pick<AppNotification, "kind" | "entities" | "title">): string | null {
  if (n.kind === "approval_needed" && n.title.startsWith(AUTOMATION_QUESTION)) return "/workflows";
  if (n.kind === "approval_needed") return "/reviews";
  if (n.entities.task) return `/tasks/${n.entities.task}`;
  if (n.entities.employee) return `/employees/${n.entities.employee}`;
  if (n.entities.account) return "/accounts";
  if (n.entities.company) return "/companies";
  return null;
}

const SEVERITY_TONE = { info: "neutral", success: "ok", warning: "warn", critical: "danger" } as const;
const severityLabel = (s: AppNotification["severity"]) => t(`app.severity.${s}`);

export function NotificationBell() {
  useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  const pop = useRef<HTMLDivElement>(null);
  const unread = useUnreadNotifications();
  const list = useNotifications(open);
  const companies = useCompanies();
  const count = unread.data ?? 0;
  // With one company the name says nothing new.
  const companyOf = (n: AppNotification) => ((companies.data?.length ?? 0) > 1 ? companies.data?.find((c) => c.id === n.entities.company)?.name : undefined);

  // Opening moves focus into the popover, so keyboard users land on what they opened.
  useEffect(() => {
    if (open) pop.current?.focus();
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      // Escape from inside the popover returns focus to the bell, not to the page top.
      const inside = root.current?.contains(document.activeElement) ?? false;
      setOpen(false);
      if (inside) button.current?.focus();
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.notifications });
  const markAll = useMutation({ mutationFn: api.notificationsMarkAllRead, onSuccess: refresh, onError: (e) => toast("error", t("app.markReadFailed"), e.message) });
  const markOne = useMutation({ mutationFn: (id: string) => api.notificationMarkRead(id), onSuccess: refresh });

  const openItem = (n: AppNotification) => {
    if (!n.read_at) markOne.mutate(n.id);
    const target = notificationTarget(n);
    if (target) {
      setOpen(false);
      navigate(target);
    }
  };

  return (
    <div className="bell" ref={root}>
      <button ref={button} type="button" className={cx("bell-btn", open && "is-active")} aria-haspopup="dialog" aria-expanded={open} aria-label={count > 0 ? t("app.notificationsUnread", { count }) : t("app.notifications")} title={t("app.notifications")} onClick={() => setOpen((o) => !o)}>
        <Bell size={15} aria-hidden />
        {count > 0 && <span className="bell-count num">{count > 99 ? "99+" : count}</span>}
      </button>
      {open && (
        <div className="bell-pop" role="dialog" aria-modal="false" aria-label={t("app.notifications")} tabIndex={-1} ref={pop}>
          <header className="bell-head">
            <strong>{t("app.notifications")}</strong>
            <Button size="sm" variant="ghost" onClick={() => markAll.mutate()} disabled={count === 0} busy={markAll.isPending}>
              {t("app.markAllRead")}
            </Button>
          </header>
          <div className="bell-body">
            {list.isPending && <Skeleton lines={3} />}
            {list.error && <ErrorState compact error={list.error} onRetry={() => void list.refetch()} />}
            {list.data && list.data.length === 0 && (
              <EmptyState compact title={t("app.noNotifications")}>
                <p>{t("app.noNotificationsBody")}</p>
              </EmptyState>
            )}
            <ul className="bell-list">
              {(list.data ?? []).map((n) => (
                <li key={n.id}>
                  <button type="button" className={cx("bell-item", !n.read_at && "is-unread")} onClick={() => openItem(n)}>
                    <StatusDot className="bell-dot" tone={SEVERITY_TONE[n.severity] ?? "neutral"} label={`${severityLabel(n.severity)}:`} />
                    <span className="bell-item-text">
                      <strong>{backendLine(n.title)}</strong>
                      {n.body && <span className="muted">{backendLine(n.body)}</span>}
                      <span className="faint">
                        {companyOf(n) ? `${companyOf(n)} · ` : ""}
                        {formatRelative(n.created_at)}
                        {n.read_at ? "" : ` · ${t("app.unread")}`}
                      </span>
                    </span>
                  </button>
                </li>
              ))}
            </ul>
          </div>
        </div>
      )}
    </div>
  );
}

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Bell } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { useNavigate } from "react-router";
import { Button, EmptyState, ErrorState, Skeleton, cx } from "@/components/ui";
import { api, type AppNotification } from "@/lib/api";
import { queryKeys } from "@/lib/events";
import { formatRelative } from "@/lib/format";
import { useNotifications, useUnreadNotifications } from "@/lib/queries";
import { toast } from "@/lib/toast";

/** Where a notification leads: the review queue for approvals, else the thing it is about. */
export function notificationTarget(n: Pick<AppNotification, "kind" | "entities">): string | null {
  if (n.kind === "approval_needed") return "/reviews";
  if (n.entities.task) return `/tasks/${n.entities.task}`;
  if (n.entities.employee) return `/employees/${n.entities.employee}`;
  if (n.entities.account) return "/accounts";
  if (n.entities.company) return "/companies";
  return null;
}

const SEVERITY_TONE = { info: "neutral", success: "ok", warning: "warn", critical: "danger" } as const;

export function NotificationBell() {
  const client = useQueryClient();
  const navigate = useNavigate();
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const unread = useUnreadNotifications();
  const list = useNotifications(open);
  const count = unread.data ?? 0;

  useEffect(() => {
    if (!open) return;
    const onDown = (e: MouseEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const refresh = () => void client.invalidateQueries({ queryKey: queryKeys.notifications });
  const markAll = useMutation({ mutationFn: api.notificationsMarkAllRead, onSuccess: refresh, onError: (e) => toast("error", "Could not mark notifications read", e.message) });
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
      <button type="button" className={cx("bell-btn", open && "is-active")} aria-haspopup="dialog" aria-expanded={open} aria-label={count > 0 ? `Notifications, ${count} unread` : "Notifications"} title="Notifications" onClick={() => setOpen((o) => !o)}>
        <Bell size={15} aria-hidden />
        {count > 0 && <span className="bell-count num">{count > 99 ? "99+" : count}</span>}
      </button>
      {open && (
        <div className="bell-pop" role="dialog" aria-label="Notifications">
          <header className="bell-head">
            <strong>Notifications</strong>
            <Button size="sm" variant="ghost" onClick={() => markAll.mutate()} disabled={count === 0} busy={markAll.isPending}>
              Mark all read
            </Button>
          </header>
          <div className="bell-body">
            {list.isPending && <Skeleton lines={3} />}
            {list.error && <ErrorState compact error={list.error} onRetry={() => void list.refetch()} />}
            {list.data && list.data.length === 0 && (
              <EmptyState compact title="No notifications">
                <p>Completed tasks, blocked or failed work and approval requests are announced here.</p>
              </EmptyState>
            )}
            <ul className="bell-list">
              {(list.data ?? []).map((n) => (
                <li key={n.id}>
                  <button type="button" className={cx("bell-item", !n.read_at && "is-unread")} onClick={() => openItem(n)}>
                    <span className={cx("bell-dot", `tone-dot-${SEVERITY_TONE[n.severity] ?? "neutral"}`)} aria-hidden />
                    <span className="bell-item-text">
                      <strong>{n.title}</strong>
                      {n.body && <span className="muted">{n.body}</span>}
                      <span className="faint">
                        {formatRelative(n.created_at)}
                        {n.read_at ? "" : " · unread"}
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

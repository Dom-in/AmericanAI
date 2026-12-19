import { Inbox } from "lucide-react";
import { useRef } from "react";
import { Badge, EmptyState, ErrorState, Kbd, Page, Panel, Skeleton } from "@/components/ui";
import { formatRelative, humanize } from "@/lib/format";
import { useApprovalsDecided, useReviewInbox } from "@/lib/queries";
import { formatNumber, t as tt, tr } from "@/lib/i18n";
import { InboxEntry } from "./InboxEntry";

export function ReviewsPage() {
  const inbox = useReviewInbox();
  const decided = useApprovalsDecided();
  const items = inbox.data?.items ?? [];
  const cards = useRef<HTMLElement>(null);

  // J and K step through the approval cards; the card itself handles A and D.
  // The inbox ranks everything waiting on you by a fixed score computed from the record.
  const step = (from: HTMLElement, delta: number) => {
    const all = [...(cards.current?.querySelectorAll<HTMLElement>("[data-approval]") ?? [])];
    all[all.indexOf(from) + delta]?.focus();
  };

  return (
    <Page title={tt("reviews.title")} description={tt("reviews.description")}>
      <section ref={cards} aria-labelledby="approvals-heading" className="stack">
        <header className="section-head">
          <h2 id="approvals-heading">{tt("reviewInbox.heading")}</h2>
          {items.some((i) => i.approval) && (
            <span className="faint key-legend">
              <Kbd>J</Kbd>
              <Kbd>K</Kbd> {tt("reviews.keyMove")} · <Kbd>Alt+A</Kbd> {tt("reviews.keyAllow")} · <Kbd>D</Kbd> {tt("reviews.keyDeny")}
            </span>
          )}
        </header>
        {inbox.data && items.length > 0 && <p className="muted">{tt("reviewInbox.summary", { total: formatNumber(items.length), unseen: formatNumber(inbox.data.unseen), changed: formatNumber(inbox.data.changed_since_seen) })}</p>}
        {inbox.error && <ErrorState error={inbox.error} title={tt("reviewInbox.loadFailed")} onRetry={() => void inbox.refetch()} />}
        {inbox.isPending && (
          <div className="panel">
            <Skeleton />
          </div>
        )}
        {inbox.data && items.length === 0 && (
          <div className="panel">
            <EmptyState compact icon={Inbox} title={tt("reviewInbox.empty")}>
              <p>{tt("reviews.noApprovalsBody")}</p>
              <p>{tt("reviews.noReviewsBody")}</p>
            </EmptyState>
          </div>
        )}
        {items.map((item) => (
          <InboxEntry key={item.key} item={item} onStep={step} />
        ))}
      </section>

      {(decided.data ?? []).length > 0 && (
        <Panel title={tt("reviews.recentlyDecided")} flush>
          <ul className="fact-list">
            {(decided.data ?? []).map((a) => (
              <li key={a.request.id}>
                <span className="truncate">
                  <span className="mono">{a.request.tool}</span> <span className="muted selectable">{a.request.summary}</span>
                </span>
                <span className="row-actions">
                  <span className="faint">
                    {a.employee_name ?? tt("reviews.unknownEmployee")} · {a.request.decided_at ? formatRelative(a.request.decided_at) : ""}
                  </span>
                  <Badge tone={a.request.status === "rejected" ? "danger" : "ok"}>{a.request.status === "executed" ? tt("reviews.allowedAndRun") : tr(`reviews.reqStatus.${a.request.status}`, humanize(a.request.status))}</Badge>
                </span>
              </li>
            ))}
          </ul>
        </Panel>
      )}
    </Page>
  );
}

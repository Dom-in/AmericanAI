/**
 * The assistant's inbox beside the conversation: the Today panel
 * (`assistant_today`), questions the assistant asked instead of guessing
 * (clarifications), and its chief-of-staff proposals with Accept / Reject and
 * a "Review staffing" button per company. Nothing here applies itself:
 * accepting a proposal carries it out as the signed-in person and shows the
 * recorded outcome.
 */
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { Check, X } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Badge, Button, ErrorState, Skeleton, Status, Switch } from "@/components/ui";
import { hasBackend, type CompanyId } from "@/lib/api";
import { assistantApi, type Today, type TodayItem } from "@/lib/api-assistant";
import { SuggestionCard } from "@/features/suggested-work/SuggestionCard";
import { isTaskSuggestion } from "@/lib/api-suggested-work";
import { assistantStaffApi, canPickCompany, type Clarification, type StaffProposal } from "@/lib/api-assistant-staff";
import { staffDetail, staffOutcome, todayIsEmpty, todayTarget } from "@/lib/assistantStaff";
import { formatRelative } from "@/lib/format";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { assistantDetail } from "@/lib/assistantReports";
import { taskTitle } from "@/lib/backendText";

export const inboxKeys = {
  today: ["assistant", "today"] as const,
  clarifications: ["assistant", "clarifications"] as const,
  staff: ["assistant", "staff-proposals"] as const,
};

function refreshInbox(client: QueryClient) {
  for (const key of Object.values(inboxKeys)) void client.invalidateQueries({ queryKey: key });
  void client.invalidateQueries({ queryKey: ["assistant"] });
}

export interface InboxCompany {
  id: CompanyId;
  name: string;
}

/** Loads the three lists and renders them; each shows its own loading and error state. */
export function AssistantInbox({ companies }: { companies: InboxCompany[] }) {
  const enabled = hasBackend();
  const today = useQuery({ queryKey: inboxKeys.today, queryFn: () => assistantApi.today(), enabled });
  const clarifications = useQuery({ queryKey: inboxKeys.clarifications, queryFn: () => assistantStaffApi.clarifications(true), enabled });
  const staff = useQuery({ queryKey: inboxKeys.staff, queryFn: () => assistantStaffApi.staffProposals({ limit: 50 }), enabled });
  return (
    <>
      <h3 className="assistant-conv-group faint">{t("assistant.todayTitle")}</h3>
      {today.isPending && enabled && <Skeleton lines={2} />}
      {today.error && <ErrorState compact error={today.error} title={t("assistant.todayFailed")} onRetry={() => void today.refetch()} />}
      {today.data && <TodayPanel today={today.data} />}

      <h3 className="assistant-conv-group faint">{t("assistant.questionsTitle")}</h3>
      {clarifications.error && <ErrorState compact error={clarifications.error} title={t("assistant.questionsFailed")} />}
      {clarifications.data && <ClarificationList items={clarifications.data} />}

      <h3 className="assistant-conv-group faint">{t("assistant.staffTitle")}</h3>
      {staff.error && <ErrorState compact error={staff.error} title={t("assistant.staffLoadFailed")} />}
      {staff.data && <StaffProposalList items={staff.data} companies={companies} />}
      <ReviewCompany companies={companies} />
    </>
  );
}

// ---- today -------------------------------------------------------------------------

export function TodayPanel({ today }: { today: Today }) {
  if (todayIsEmpty(today)) return <p className="conv-list-empty faint">{t("assistant.todayEmpty")}</p>;
  const groups: [string, TodayItem[]][] = [
    [t("assistant.todayNeedsYou"), today.needs_you],
    [t("assistant.todayInProgress"), today.in_progress],
    [t("assistant.todayDone"), today.done_today],
  ];
  return (
    <div className="assistant-inbox-group">
      {groups
        .filter(([, items]) => items.length > 0)
        .map(([label, items]) => (
          <section key={label} aria-label={label}>
            <p className="faint assistant-note">
              {label} · {items.length}
            </p>
            <ul>
              {items.map((item) => (
                <li key={`${item.kind}:${item.id}`} className="conv-row">
                  <Link to={todayTarget(item)} className="conv-item" title={`${taskTitle(item.title)}: ${assistantDetail(item.detail)}`}>
                    <span className="truncate conv-title">{taskTitle(item.title)}</span>
                    <span className="conv-meta truncate">
                      {item.company_name}
                      {item.detail ? ` · ${assistantDetail(item.detail)}` : ""}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        ))}
    </div>
  );
}

// ---- clarifications --------------------------------------------------------------------

export function ClarificationList({ items }: { items: Clarification[] }) {
  if (items.length === 0) return <p className="conv-list-empty faint">{t("assistant.questionsEmpty")}</p>;
  return (
    <div className="assistant-inbox-group">
      {items.map((c) => (
        <ClarificationCard key={c.id} clarification={c} />
      ))}
    </div>
  );
}

function ClarificationCard({ clarification: c }: { clarification: Clarification }) {
  const client = useQueryClient();
  const pick = useMutation({
    mutationFn: (company: CompanyId) => assistantStaffApi.chooseCompany(c.id, company),
    onSettled: () => refreshInbox(client),
    onError: (e) => toast("error", t("assistant.questionFailed"), e.message),
  });
  const dismiss = useMutation({
    mutationFn: () => assistantStaffApi.dismissClarification(c.id),
    onSettled: () => refreshInbox(client),
    onError: (e) => toast("error", t("assistant.questionFailed"), e.message),
  });
  const busy = pick.isPending || dismiss.isPending;
  return (
    <div className="assistant-card assistant-card-warn">
      <div className="assistant-card-title">{c.question}</div>
      {c.reason && <div className="assistant-card-detail faint">{t("assistant.assistantReasoning", { reason: c.reason })}</div>}
      {canPickCompany(c) && c.candidates.length > 0 && (
        <div className="assistant-card-actions">
          {c.candidates.map((company) => (
            <Button
              key={company.id}
              size="sm"
              variant={company.id === c.suggested_company_id ? "primary" : "secondary"}
              onClick={() => pick.mutate(company.id)}
              busy={pick.isPending && pick.variables === company.id}
              disabled={busy}
            >
              {t("assistant.sendToCompany", { company: company.name })}
            </Button>
          ))}
        </div>
      )}
      <div className="assistant-card-foot">
        <span className="faint">{t("assistant.asked", { time: formatRelative(c.created_at) })}</span>
        <Button size="sm" variant="ghost" icon={X} onClick={() => dismiss.mutate()} busy={dismiss.isPending} disabled={busy}>
          {t("assistant.dismiss")}
        </Button>
      </div>
    </div>
  );
}

// ---- staff proposals ----------------------------------------------------------------------

export function StaffProposalList({ items, companies }: { items: StaffProposal[]; companies: InboxCompany[] }) {
  if (items.length === 0) return <p className="conv-list-empty faint">{t("assistant.staffEmpty")}</p>;
  const names = new Map(companies.map((c) => [c.id, c.name]));
  return (
    <div className="assistant-inbox-group">
      {items.map((p) => {
        const companyName = names.get(p.company_id) ?? null;
        return p.status === "pending" && isTaskSuggestion(p) ? (
          <SuggestionCard key={p.id} proposal={p} companyName={companyName} />
        ) : (
          <StaffProposalCard key={p.id} proposal={p} companyName={companyName} />
        );
      })}
    </div>
  );
}

function StaffProposalCard({ proposal: p, companyName }: { proposal: StaffProposal; companyName: string | null }) {
  const client = useQueryClient();
  const [enableAutomation, setEnableAutomation] = useState(false);
  const decide = useMutation({
    mutationFn: (accept: boolean) => (accept ? assistantStaffApi.acceptStaffProposal(p.id, { enableAutomation }) : assistantStaffApi.rejectStaffProposal(p.id)),
    onSuccess: (done) => {
      if (done.apply_result === "failed") toast("error", t("assistant.staffFailed"), done.apply_note ?? "");
    },
    onSettled: () => refreshInbox(client),
    onError: (e) => toast("error", t("assistant.staffDecideFailed"), e.message),
  });
  const outcome = staffOutcome(p);
  const pending = p.status === "pending";
  return (
    <div className={pending ? "assistant-card assistant-card-warn" : "assistant-card"}>
      <div className="assistant-card-head">
        <span className="assistant-card-title">{p.summary}</span>
        <Status tone={outcome.tone}>{outcome.label}</Status>
      </div>
      {companyName && <div className="faint">{companyName}</div>}
      <ul className="assistant-proposal-list">
        {staffDetail(p.action).map((line, i) => (
          <li key={i} className="assistant-card-detail">
            {line}
          </li>
        ))}
      </ul>
      <div className="assistant-card-detail faint">{p.reason_source === "model" ? t("assistant.assistantReasoning", { reason: p.reason }) : p.reason}</div>
      {p.apply_note && <div className="assistant-card-detail">{p.apply_note}</div>}
      {pending && p.action.type === "add_automation" && (
        <Switch checked={enableAutomation} onChange={setEnableAutomation} label={t("assistant.staffSwitchOn")} compact />
      )}
      <div className="assistant-card-foot">
        <span className="faint">{pending ? t("assistant.staffExpires", { time: formatRelative(p.expires_at) }) : t("assistant.decided", { time: formatRelative(p.decided_at ?? p.created_at) })}</span>
        {pending && (
          <span className="assistant-card-actions">
            <Button size="sm" variant="ghost" icon={X} onClick={() => decide.mutate(false)} busy={decide.isPending && decide.variables === false} disabled={decide.isPending}>
              {t("assistant.staffReject")}
            </Button>
            <Button size="sm" variant="primary" icon={Check} onClick={() => decide.mutate(true)} busy={decide.isPending && decide.variables === true} disabled={decide.isPending}>
              {t("assistant.staffAccept")}
            </Button>
          </span>
        )}
      </div>
    </div>
  );
}

export function ReviewCompany({ companies }: { companies: InboxCompany[] }) {
  const client = useQueryClient();
  const [company, setCompany] = useState<CompanyId | "">("");
  const review = useMutation({
    mutationFn: (id: CompanyId) => assistantStaffApi.reviewCompany(id),
    onSuccess: (r) => {
      toast("success", t("assistant.reviewDone", { count: r.drafted.length }), r.skipped.join(" "));
    },
    onSettled: () => refreshInbox(client),
    onError: (e) => toast("error", t("assistant.reviewFailed"), e.message),
  });
  if (companies.length === 0) return null;
  const chosen = company || companies[0]!.id;
  return (
    <div className="assistant-card-actions">
      <select className="select" aria-label={t("assistant.reviewCompanyLabel")} value={chosen} onChange={(e) => setCompany(e.target.value)} disabled={review.isPending}>
        {companies.map((c) => (
          <option key={c.id} value={c.id}>
            {c.name}
          </option>
        ))}
      </select>
      <Button size="sm" onClick={() => review.mutate(chosen)} busy={review.isPending}>
        {t("assistant.reviewStaffing")}
      </Button>
      {review.data && review.data.company_id === chosen && <Badge tone="accent">{review.data.drafted.length}</Badge>}
    </div>
  );
}

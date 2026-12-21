import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRef, useState, type KeyboardEvent } from "react";
import { Link } from "react-router";
import { Avatar, RiskMark } from "@/components/work";
import { Button, ErrorState } from "@/components/ui";
import { rich } from "@/components/RichText";
import { api, type ApprovalOutcome, type ApprovalView } from "@/lib/api";
import { reviewInboxApi } from "@/lib/api-review-inbox";
import { askText } from "@/lib/ask";
import { queryKeys } from "@/lib/events";
import { focusProgrammatically } from "@/lib/focusReturn";
import { toast } from "@/lib/toast";
import { prettyArguments } from "@/lib/work";
import { t as tt } from "@/lib/i18n";
import { GrantChoices } from "@/features/permissions/GrantChoices";
import { DraftText } from "@/features/draft-cards/DraftText";
import { withTexts } from "@/features/draft-cards/logic";
import { SecretHold } from "@/features/secret-check/SecretHold";
import { MoreOptions } from "@/features/tasks/MoreOptions";
import { useDraftCard } from "@/features/draft-cards/useDraftCard";
import { draftCardsApi } from "@/lib/api-draft-cards";
import { WaitingSince } from "@/features/stale-approvals/WaitingSince";
import { taskTitle } from "@/lib/backendText";

/** Why a held action of someone who is retired or suspended can only be denied. */
export function leftDenyOnly(left: NonNullable<ApprovalView["left"]>, name: string | null): string {
  return tt(left === "task_employee_retired" ? "backend.deny.retired" : "backend.deny.suspended", { name: name ?? tt("reviews.anEmployee") });
}

function reportOutcome(outcome: ApprovalOutcome, approved: boolean) {
  const continued = outcome.resumed ? tt("reviews.continuing") : tt("reviews.notContinued", { reason: outcome.not_resumed_reason ?? tt("reviews.noReason") });
  if (!approved) {
    toast("info", tt("reviews.deniedToast"), continued);
    return;
  }
  const result = outcome.result;
  if (result && result.status !== "success") toast("error", tt("reviews.allowedFailed"), `${result.error?.message ?? result.content} ${continued}`);
  else toast("success", tt("reviews.allowedRan"), continued);
}

/**
 * Where focus goes once a decision removes this card: the next card, else the previous one,
 * else the Approvals heading. Chosen before the card disappears.
 */
function focusAfterDecision(card: HTMLElement | null): () => void {
  const all = [...document.querySelectorAll<HTMLElement>("[data-approval]")];
  const i = card ? all.indexOf(card) : -1;
  const next = i >= 0 ? (all[i + 1] ?? all[i - 1] ?? null) : null;
  return () => {
    if (card?.isConnected && card.contains(document.activeElement)) return;
    // In the split inbox only the selected item's card exists: the next one replaces it.
    const replacement = next?.isConnected ? next : document.querySelector<HTMLElement>("[data-approval], .inbox-row.is-selected");
    if (replacement && replacement !== card) replacement.focus();
    else {
      const heading = document.getElementById("approvals-heading");
      if (heading) focusProgrammatically(heading);
    }
  };
}

/**
 * A held tool call. In the inbox, `fingerprint` is what the owner is looking at: allowing
 * goes through `review_inbox_approve`, which refuses when the call or its run's changes moved
 * on since, then takes the same approval path (authorised and audited) as before.
 */
export function ApprovalCard({ view, fingerprint, onStep }: { view: ApprovalView; fingerprint?: string; onStep: (from: HTMLElement, delta: number) => void }) {
  const client = useQueryClient();
  const r = view.request;
  const cardRef = useRef<HTMLElement>(null);
  const [denying, setDenying] = useState(false);
  const [reason, setReason] = useState("");
  const draft = useDraftCard(r.id);
  // They may use no tool any more, so once allowed it could never run: only "Deny" is left.
  const left = view.left ?? null;
  const decide = useMutation({
    mutationFn: (approve: boolean) => {
      if (!approve) return api.approvalReject(r.id, reason.trim() || null);
      // The owner changed the text: the approval is for exactly that text, checked again in Rust.
      if (draft.isChanged) return draftCardsApi.approve(r.id, { digest: draft.digest, texts: { ...draft.changed }, fingerprint: fingerprint ?? null, note: null });
      return fingerprint ? reviewInboxApi.approve(r.id, fingerprint, null) : api.approvalApprove(r.id, null);
    },
    onSuccess: async (outcome, approve) => {
      const refocus = focusAfterDecision(cardRef.current);
      reportOutcome(outcome, approve);
      await Promise.all([queryKeys.approvals, queryKeys.reviews, queryKeys.work, queryKeys.tasks].map((key) => client.invalidateQueries({ queryKey: key })));
      refocus();
    },
    // A refusal because the item changed reloads the inbox, so the new version is shown.
    onError: () => void client.invalidateQueries({ queryKey: queryKeys.reviews }),
  });

  const onKeyDown = (e: KeyboardEvent<HTMLElement>) => {
    // Only when the card itself has focus: typing a reason must not trigger a decision.
    if (e.target !== e.currentTarget || e.ctrlKey || e.metaKey || decide.isPending) return;
    const key = e.key.toLowerCase();
    // Allowing runs a real action, so it needs Alt: a stray key or a dictated word must not approve.
    if (e.altKey) {
      if (key !== "a" || draft.isBlank || left) return;
      decide.mutate(true);
    } else if (key === "j") onStep(e.currentTarget, 1);
    else if (key === "k") onStep(e.currentTarget, -1);
    else if (key === "d") setDenying(true);
    else return;
    e.preventDefault();
  };

  const details = (
    <div className="approval-action">
      <div className="approval-action-head">
        <span>{tt("reviews.exactlyWhat")}</span>
        <span className="faint">{r.effect === "read" ? tt("reviews.effectRead") : r.effect === "write" ? tt("reviews.effectWrite") : tt("reviews.effectNetwork")}</span>
      </div>
      <pre className="code-plain selectable">{prettyArguments(withTexts(r.arguments, draft.changed))}</pre>
      <div className="approval-cwd">
        <span className="faint">{tt("reviews.technicalName")}</span> <span className="mono selectable">{r.tool}</span>
      </div>
      <div className="approval-cwd">
        <span className="faint">{tt("reviews.workingFolder")}</span> <span className="mono selectable">{r.workspace_root || tt("reviews.noneLower")}</span>
      </div>
    </div>
  );

  return (
    <article ref={cardRef} className="approval-card" data-approval tabIndex={0} aria-keyshortcuts={left ? "D J K" : "Alt+A D J K"} onKeyDown={onKeyDown} aria-label={tt("reviews.requestFrom", { name: view.employee_name ?? tt("reviews.anEmployee"), summary: r.summary })}>
      <header className="approval-who">
        <Avatar id={r.employee_id ?? undefined} name={view.employee_name ?? "?"} />
        <div className="approval-who-text">
          <strong>
            {rich(askText(r.tool), {
              name: view.employee_name ? (
                <Link to={`/employees/${r.employee_id}`} className="strong-link">
                  {view.employee_name}
                </Link>
              ) : (
                tt("reviews.unknownEmployee")
              ),
            })}
          </strong>
          <small className="muted">
            {[view.employee_title, view.company_name].filter(Boolean).join(" · ")}
            {r.task_id && (
              <>
                {` · ${tt("reviews.for")} `}
                <Link to={`/tasks/${r.task_id}`} className="link-btn">
                  {taskTitle(view.task_title) ?? tt("reviews.aTask")}
                </Link>
              </>
            )}
            {" · "}
            <WaitingSince since={r.created_at} />
          </small>
        </div>
        <RiskMark risk={r.risk} />
      </header>

      {r.outgoing ? (
        <>
          <SecretHold hold={r.outgoing} tool={r.tool} name={view.employee_name} />
          <MoreOptions label={tt("secretCheck.details")}>
            <p className="approval-summary selectable">{r.summary}</p>
            {details}
          </MoreOptions>
          {!left && <p className="muted approval-why">{tt("secretCheck.onceHint")}</p>}
        </>
      ) : (
        <>
          <p className="approval-summary selectable">{r.summary}</p>
          <DraftText draft={draft} tool={r.tool} disabled={decide.isPending || left !== null} />
          {details}
          {!left && (
            <p className="muted approval-why">
              {tt(view.policy === "always_ask" ? "reviews.why.always_ask" : view.policy === "ask_for_high_risk" ? "reviews.why.ask_for_high_risk" : "reviews.why.authority")}{" "}
              {tt("reviews.allowingRunsOnce")}
            </p>
          )}
          {!left && !denying && !draft.isChanged && <GrantChoices approvalId={r.id} disabled={decide.isPending} />}
        </>
      )}
      {left && <p className="approval-why">{leftDenyOnly(left, view.employee_name)}</p>}
      {decide.error && <ErrorState compact error={decide.error} title={tt("reviews.decisionFailed")} />}
      {denying && (
        <label className="approval-reason">
          <span>{tt("reviews.reasonLabel")}</span>
          <input
            className="input"
            value={reason}
            autoFocus
            onChange={(e) => setReason(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") decide.mutate(false);
              if (e.key === "Escape") {
                e.stopPropagation();
                setDenying(false);
              }
            }}
          />
        </label>
      )}
      <footer className="approval-actions">
        {denying ? (
          <>
            <Button variant="ghost" onClick={() => setDenying(false)}>
              {tt("common.back")}
            </Button>
            <Button variant="danger" onClick={() => decide.mutate(false)} busy={decide.isPending}>
              {tt("reviews.deny")}
            </Button>
          </>
        ) : (
          <>
            <Button onClick={() => setDenying(true)} disabled={decide.isPending}>
              {tt("reviews.deny")}
            </Button>
            {!left && (
              <Button variant="primary" onClick={() => decide.mutate(true)} busy={decide.isPending} why={draft.isBlank && tt("whyOff.write")}>
                {r.outgoing ? tt("secretCheck.send") : draft.isChanged ? tt("draftCards.send") : tt("reviews.allowOnce")}
              </Button>
            )}
          </>
        )}
      </footer>
    </article>
  );
}

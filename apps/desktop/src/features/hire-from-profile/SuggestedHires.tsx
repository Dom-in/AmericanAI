/**
 * Suggested hires: proposals from the CEO, a manager, the assistant or the
 * planner. Each shows who asked, why, and the task it is for. Accept and Edit
 * open the Hire dialog (Accept at its confirmation step); Reject records the
 * decision. Nothing applies on its own.
 */
import { Check, Pencil, UserPlus, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Badge, Button, EmptyState, ErrorState, Panel, Skeleton } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { HireDialog, type HireInitial } from "./HireDialog";
import { SOURCE_LABEL, pendingSuggestions } from "./logic";
import type { HireApi, HireOrg, HireOutcome, SuggestedHire } from "./types";
import "./hire-from-profile.css";

export interface SuggestedHiresPanelProps {
  api: HireApi;
  org: HireOrg;
  /** Shows nothing at all while there is nothing to suggest. */
  hideEmpty?: boolean;
  /** Called after any decision, e.g. to refresh the team. */
  onDecided?: (outcome: HireOutcome | null) => void;
}

type Load = { status: "loading" } | { status: "error"; error: unknown } | { status: "ready"; list: SuggestedHire[] };

export function SuggestedHiresPanel({ api, org, hideEmpty = false, onDecided }: SuggestedHiresPanelProps) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ status: "loading" });
  const [attempt, setAttempt] = useState(0);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    setLoad((l) => (l.status === "ready" ? l : { status: "loading" }));
    api.listHireProposals(org.company_id).then(
      (list) => live && setLoad({ status: "ready", list }),
      (error: unknown) => live && setLoad({ status: "error", error }),
    );
    return () => {
      live = false;
    };
  }, [api, org.company_id, attempt]);

  if (hideEmpty && (load.status === "loading" || (load.status === "ready" && pendingSuggestions(load.list).length === 0))) return null;
  return (
    <Panel title={t("hireFromProfile.suggestedTitle")} className="hfp-suggested">
      {load.status === "loading" && <Skeleton lines={3} />}
      {load.status === "error" && <ErrorState compact error={load.error} title={t("hireFromProfile.suggestedLoadError")} onRetry={reload} />}
      {load.status === "ready" && (
        <SuggestedHiresList
          api={api}
          org={org}
          list={load.list}
          onDecided={(o) => {
            reload();
            onDecided?.(o);
          }}
        />
      )}
    </Panel>
  );
}

export interface SuggestedHiresListProps {
  api: HireApi;
  org: HireOrg;
  list: SuggestedHire[];
  onDecided: (outcome: HireOutcome | null) => void;
}

/** The list once data has arrived. Exported for tests. */
export function SuggestedHiresList({ api, org, list, onDecided }: SuggestedHiresListProps) {
  const t = useT();
  const pending = pendingSuggestions(list);
  const [hiring, setHiring] = useState<HireInitial | null>(null);
  const [rejecting, setRejecting] = useState<SuggestedHire | null>(null);

  if (pending.length === 0) {
    return (
      <EmptyState compact icon={UserPlus} title={t("hireFromProfile.noSuggested")}>
        {t("hireFromProfile.noSuggestedBody")}
      </EmptyState>
    );
  }

  const open = (s: SuggestedHire, step: "details" | "confirm") =>
    setHiring({
      profileId: s.proposal.profile_id,
      departmentId: s.proposal.department_id,
      name: s.proposal.request.name,
      preferredModels: s.proposal.request.model_policy.preferred_models,
      suggestionId: s.id,
      step,
    });

  return (
    <>
      <ul className="hfp-suggestions">
        {pending.map((s) => (
          <li key={s.id} className="hfp-suggestion">
            <div className="hfp-suggestion-main">
              <div className="hfp-suggestion-head">
                <strong>{t("hireFromProfile.hireA", { title: s.proposal.profile_title })}</strong>
                {s.proposal.requires_authorisation && <Badge tone="warn">{t("hireFromProfile.needsPurpose")}</Badge>}
              </div>
              <p className="hfp-faint">
                {t("hireFromProfile.proposedBy", { name: s.requested_by_name })} <Badge>{SOURCE_LABEL[s.source]}</Badge>
              </p>
              <p className="hfp-reason">
                <span className="hfp-label">{t("hireFromProfile.why")} </span>
                {s.reason}
              </p>
              <p className="hfp-faint">{s.task ? t("hireFromProfile.forTask", { title: s.task.title }) : t("hireFromProfile.noTask")}</p>
              {s.proposal.tools_withheld.length > 0 && <p className="hfp-faint">{t("hireFromProfile.wouldWithhold", { tools: s.proposal.tools_withheld.join(", ") })}</p>}
            </div>
            <div className="hfp-suggestion-actions">
              <Button size="sm" variant="ghost" icon={X} onClick={() => setRejecting(s)} aria-label={t("hireFromProfile.rejectLabel", { title: s.proposal.profile_title })}>
                {t("hireFromProfile.reject")}
              </Button>
              <Button size="sm" icon={Pencil} onClick={() => open(s, "details")} aria-label={t("hireFromProfile.editLabel", { title: s.proposal.profile_title })}>
                {t("hireFromProfile.edit")}
              </Button>
              <Button size="sm" variant="primary" icon={Check} onClick={() => open(s, "confirm")} aria-label={t("hireFromProfile.acceptLabel", { title: s.proposal.profile_title })}>
                {t("hireFromProfile.accept")}
              </Button>
            </div>
          </li>
        ))}
      </ul>
      {hiring && (
        <HireDialog
          api={api}
          org={org}
          open
          initial={hiring}
          onClose={() => setHiring(null)}
          onHired={(o) => onDecided(o)}
        />
      )}
      {rejecting && (
        <RejectDialog
          suggestion={rejecting}
          onClose={() => setRejecting(null)}
          reject={async (reason) => {
            await api.decideHireProposal(rejecting.id, { decision: "reject", reason });
            setRejecting(null);
            onDecided(null);
          }}
        />
      )}
    </>
  );
}

function RejectDialog({ suggestion, onClose, reject }: { suggestion: SuggestedHire; onClose: () => void; reject: (reason: string | null) => Promise<void> }) {
  const t = useT();
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<unknown>(null);
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={t("hireFromProfile.rejectTitle", { title: suggestion.proposal.profile_title })}
      footer={
        <>
          <Button variant="ghost" onClick={onClose} disabled={busy}>
            {t("common.cancel")}
          </Button>
          <Button
            variant="danger"
            busy={busy}
            onClick={() => {
              setBusy(true);
              setError(null);
              reject(reason.trim() || null).catch((e: unknown) => {
                setError(e);
                setBusy(false);
              });
            }}
          >
            {t("hireFromProfile.reject")}
          </Button>
        </>
      }
    >
      <div className="hfp-form">
        <p className="hfp-faint">{t("hireFromProfile.rejectNote", { name: suggestion.requested_by_name })}</p>
        <div className="field">
          <label className="field-label" htmlFor="hfp-reject-reason">
            {t("hireFromProfile.reason")} <span className="field-optional">{t("hireFromProfile.optional")}</span>
          </label>
          <textarea id="hfp-reject-reason" className="textarea" rows={3} value={reason} onChange={(e) => setReason(e.target.value)} />
        </div>
        {error != null && <ErrorState compact error={error} title={t("hireFromProfile.rejectError")} />}
      </div>
    </Dialog>
  );
}

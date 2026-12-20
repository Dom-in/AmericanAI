/**
 * Grant choices on an approval card: why no grant covered the call, and
 * "Allow for this run" / "Always allow" for exactly this call. Each approves
 * and runs the call once, then creates the grant; the backend refuses what is
 * one-time-only (deletions, critical risk) or forbidden in the company.
 */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "@/components/ui";
import type { ApprovalId } from "@/lib/api";
import { grantsApi, type GrantDecision } from "@/lib/api-grants";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

type Choice = "run" | "standing";

export function GrantChoices({ approvalId, disabled }: { approvalId: ApprovalId; disabled?: boolean }) {
  const client = useQueryClient();
  const options = useQuery({ queryKey: [...GRANTS_KEY, "options", approvalId], queryFn: () => grantsApi.options(approvalId) });
  const make = useMutation({
    mutationFn: (choice: Choice) => (choice === "run" ? grantsApi.allowForRun(approvalId, null) : grantsApi.createStanding(approvalId, null, null)),
    onSuccess: async (decision: GrantDecision) => {
      if (decision.grant) toast("success", t("permissions.grantMade", { tool: decision.outcome.request.tool }));
      else toast("error", t("permissions.grantNotMade"), decision.grant_error ?? undefined);
      await Promise.all([queryKeys.approvals, queryKeys.work, queryKeys.tasks, GRANTS_KEY].map((key) => client.invalidateQueries({ queryKey: key })));
    },
    onError: (e) => toast("error", t("permissions.grantNotMade"), e instanceof Error ? e.message : String(e)),
  });

  // Unavailable options are simply not offered; the plain "Allow once" stays.
  if (!options.data) return null;
  const o = options.data;
  return (
    <div className="approval-grants">
      {o.grant_note && <p className="faint">{t("permissions.grantNote", { note: o.grant_note })}</p>}
      {o.suggestion && <p className="muted">{o.suggestion.explanation}</p>}
      {o.not_offered && <p className="faint">{t("permissions.grantNotOffered", { reason: o.not_offered })}</p>}
      {(o.can_allow_for_run || o.can_always_allow) && (
        <div className="row-actions">
          {o.can_allow_for_run && (
            <Button size="sm" onClick={() => make.mutate("run")} disabled={disabled} busy={make.isPending && make.variables === "run"}>
              {t("permissions.allowForRun")}
            </Button>
          )}
          {o.can_always_allow && (
            <Button size="sm" variant="ghost" onClick={() => make.mutate("standing")} disabled={disabled} busy={make.isPending && make.variables === "standing"}>
              {t("permissions.alwaysAllow")}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

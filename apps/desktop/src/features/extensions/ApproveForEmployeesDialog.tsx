import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { extensionsApi, type McpServerView, type RiskLevel } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { toast } from "@/lib/toast";
import { rich } from "@/components/RichText";
import { plural, useT } from "@/lib/i18n";

const CONFIRM_WORD = "APPROVE";

/**
 * The owner's decision to let AI employees use a server's tools, as listed
 * now. Explicit confirmation: the server is third-party and untrusted.
 */
export function ApproveForEmployeesDialog({ view, onClose }: { view: McpServerView | null; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const [typed, setTyped] = useState("");
  const [risks, setRisks] = useState<Record<string, RiskLevel>>({});
  const approve = useMutation({
    mutationFn: (v: McpServerView) => extensionsApi.mcpApproveForEmployees(v.server.id, v.workforce.tool_list_hash, risks),
    onSuccess: (v) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      toast("success", t("extensions.approvedToast", { name: v.server.name }), t("extensions.approvedToastBody"));
      close();
    },
  });
  const close = () => {
    setTyped("");
    setRisks({});
    approve.reset();
    onClose();
  };
  const usable = view?.workforce.tools.filter((tool) => tool.usable) ?? [];
  return (
    <Dialog
      open={view !== null}
      onClose={close}
      size="lg"
      title={view ? t("extensions.approveTitle", { name: view.server.name }) : t("extensions.approveForEmployees")}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            {t("common.cancel")}
          </Button>
          <Button variant="danger" busy={approve.isPending} why={typed !== CONFIRM_WORD && t("whyOff.typeWord")} disabled={!view} onClick={() => view && approve.mutate(view)}>
            {t("extensions.approveForEmployees")}
          </Button>
        </>
      }
    >
      {view && (
        <div className="form">
          <p>
            <strong>{t("extensions.thirdPartyWarning")}</strong> {t("extensions.thirdPartyBody")}
          </p>
          <p className="muted">
            {plural("extensions.approvalCovers", usable.length)} {rich(t("extensions.needsPermission"), { permission: <span className="mono">{view.permission}</span> })}
          </p>
          <ul className="fact-list">
            {usable.map((tool) => (
              <li key={tool.exposed_name}>
                <span>
                  <span className="mono">{tool.exposed_name}</span>
                  <br />
                  <span className="muted selectable">{t("extensions.serverSays", { text: tool.description || t("extensions.noDescription") })}</span>
                  {(tool.policy.requires_approval || view.server.trust === "untrusted" || tool.policy.risk === "critical") && (
                    <>
                      <br />
                      <span className="faint">{t("extensions.everyCallWaits")}</span>
                    </>
                  )}
                </span>
                <select
                  className="select select-inline"
                  aria-label={t("extensions.riskOf", { tool: tool.exposed_name })}
                  value={risks[tool.exposed_name] ?? ""}
                  onChange={(e) => {
                    const value = e.target.value as RiskLevel | "";
                    setRisks((r) => {
                      const next = { ...r };
                      if (value) next[tool.exposed_name] = value;
                      else delete next[tool.exposed_name];
                      return next;
                    });
                  }}
                >
                  <option value="">{t("extensions.riskDefault")}</option>
                  <option value="low">{t("extensions.riskLow")}</option>
                  <option value="medium">{t("extensions.riskMedium")}</option>
                  <option value="high">{t("extensions.riskHigh")}</option>
                  <option value="critical">{t("extensions.riskCritical")}</option>
                </select>
              </li>
            ))}
          </ul>
          <Field label={t("extensions.typeToConfirm", { word: CONFIRM_WORD })}>{(p) => <input className="input mono" value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" {...p} />}</Field>
          {approve.error && <ErrorState compact error={approve.error} title={t("extensions.approvalFailed")} />}
        </div>
      )}
    </Dialog>
  );
}

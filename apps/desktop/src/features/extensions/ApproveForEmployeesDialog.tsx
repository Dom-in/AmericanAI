import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { extensionsApi, type McpServerView, type RiskLevel } from "@/lib/api-extensions";
import { queryKeys } from "@/lib/events";
import { toast } from "@/lib/toast";

const CONFIRM_WORD = "APPROVE";

/**
 * The owner's decision to let AI employees use a server's tools, as listed
 * now. Explicit confirmation: the server is third-party and untrusted.
 */
export function ApproveForEmployeesDialog({ view, onClose }: { view: McpServerView | null; onClose: () => void }) {
  const client = useQueryClient();
  const [typed, setTyped] = useState("");
  const [risks, setRisks] = useState<Record<string, RiskLevel>>({});
  const approve = useMutation({
    mutationFn: (v: McpServerView) => extensionsApi.mcpApproveForEmployees(v.server.id, v.workforce.tool_list_hash, risks),
    onSuccess: (v) => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      toast("success", `${v.server.name} approved for employees`, "Grant it to a company and an employee, then restart AmericanAI.");
      close();
    },
  });
  const close = () => {
    setTyped("");
    setRisks({});
    approve.reset();
    onClose();
  };
  const usable = view?.workforce.tools.filter((t) => t.usable) ?? [];
  return (
    <Dialog
      open={view !== null}
      onClose={close}
      size="lg"
      title={view ? `Let employees use ${view.server.name}?` : "Approve for employees"}
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
          <Button variant="danger" busy={approve.isPending} disabled={typed !== CONFIRM_WORD || !view} onClick={() => view && approve.mutate(view)}>
            Approve for employees
          </Button>
        </>
      }
    >
      {view && (
        <div className="form">
          <p>
            <strong>This server is third-party software you do not control.</strong> AI employees will send it data from their work, and what it returns may be wrong or try to make them do something else. Its answers are always marked as untrusted, and each call still passes the employee's
            permissions, the company's approval policy and the emergency stop.
          </p>
          <p className="muted">
            This approval covers exactly the {usable.length} enabled {usable.length === 1 ? "tool" : "tools"} listed below. If the server adds, removes or changes a tool, the approval is withdrawn automatically. Employees also need <span className="mono">{view.permission}</span> from both their company and
            their own grants, and the tools reach them after AmericanAI restarts.
          </p>
          <ul className="fact-list">
            {usable.map((t) => (
              <li key={t.exposed_name}>
                <span>
                  <span className="mono">{t.exposed_name}</span>
                  <br />
                  <span className="muted selectable">The server says: {t.description || "no description"}</span>
                  {(t.policy.requires_approval || view.server.trust === "untrusted" || t.policy.risk === "critical") && (
                    <>
                      <br />
                      <span className="faint">Every call waits for your approval, under any company policy.</span>
                    </>
                  )}
                </span>
                <select
                  className="select select-inline"
                  aria-label={`Risk of ${t.exposed_name} for employees`}
                  value={risks[t.exposed_name] ?? ""}
                  onChange={(e) => {
                    const value = e.target.value as RiskLevel | "";
                    setRisks((r) => {
                      const next = { ...r };
                      if (value) next[t.exposed_name] = value;
                      else delete next[t.exposed_name];
                      return next;
                    });
                  }}
                >
                  <option value="">Risk: default (high; medium if it claims to only read)</option>
                  <option value="low">Risk: low</option>
                  <option value="medium">Risk: medium</option>
                  <option value="high">Risk: high</option>
                  <option value="critical">Risk: critical</option>
                </select>
              </li>
            ))}
          </ul>
          <Field label={`Type ${CONFIRM_WORD} to confirm`}>{(p) => <input className="input mono" value={typed} onChange={(e) => setTyped(e.target.value)} autoComplete="off" {...p} />}</Field>
          {approve.error && <ErrorState compact error={approve.error} title="The approval was not recorded" />}
        </div>
      )}
    </Dialog>
  );
}

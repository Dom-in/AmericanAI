import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Plus } from "lucide-react";
import { useState, type FormEvent } from "react";
import { Button, Field, Panel } from "@/components/ui";
import { extAgentsApi, type ExtAgentView } from "@/lib/api-ext-agents";
import { queryKeys } from "@/lib/events";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { acpAgentSpec, programOk, splitArguments } from "./acp-spec";

/**
 * Adds an agent program of the owner's own choice that speaks the open Agent
 * Client Protocol. It is saved switched on like any other, and its first
 * launch still waits for the owner's approval.
 */
export function AddAcpAgent({ agents }: { agents: ExtAgentView[] }) {
  const client = useQueryClient();
  const [open, setOpen] = useState(false);
  const [name, setName] = useState("");
  const [program, setProgram] = useState("");
  const [args, setArgs] = useState("");
  const [terms, setTerms] = useState(false);
  const [risk, setRisk] = useState(false);

  const close = () => {
    setOpen(false);
    setName("");
    setProgram("");
    setArgs("");
    setTerms(false);
    setRisk(false);
  };
  const save = useMutation({
    mutationFn: () =>
      extAgentsApi.save(
        acpAgentSpec(
          { name, program, startArguments: args },
          agents.map((a) => a.spec.id),
          { terms: t("acpAgents.termsSource"), noKey: t("acpAgents.noKey"), sandbox: t("acpAgents.sandboxNote") },
        ),
      ),
    onSuccess: () => {
      toast("info", t("acpAgents.added", { name: name.trim() }), t("acpAgents.addedNext"));
      close();
      void client.invalidateQueries({ queryKey: queryKeys.extAgents });
    },
    onError: (e: Error) => toast("error", t("acpAgents.addFailed"), e.message),
  });

  const programError = program.trim() && !programOk(program) ? t("acpAgents.programBad") : null;
  const argsError = splitArguments(args) === null ? t("acpAgents.argsBad") : null;
  const ready = name.trim() !== "" && programOk(program) && !argsError && terms && risk;
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (ready && !save.isPending) save.mutate();
  };

  return (
    <Panel title={t("acpAgents.title")}>
      <p className="ext-agent-note">{t("acpAgents.intro")}</p>
      {!open ? (
        <div className="ext-agent-actions acp-open">
          <Button size="sm" icon={Plus} onClick={() => setOpen(true)}>
            {t("acpAgents.open")}
          </Button>
        </div>
      ) : (
        <form className="acp-add" onSubmit={submit}>
          <Field label={t("acpAgents.name")}>{(p) => <input className="input" value={name} maxLength={40} onChange={(e) => setName(e.target.value)} autoFocus {...p} />}</Field>
          <Field label={t("acpAgents.program")} hint={t("acpAgents.programHint")} error={programError}>
            {(p) => <input className="input" value={program} maxLength={1000} spellCheck={false} onChange={(e) => setProgram(e.target.value)} {...p} />}
          </Field>
          <Field label={t("acpAgents.args")} hint={t("acpAgents.argsHint")} error={argsError} optional>
            {(p) => <input className="input" value={args} maxLength={2000} spellCheck={false} onChange={(e) => setArgs(e.target.value)} {...p} />}
          </Field>
          <label className="acp-check">
            <input type="checkbox" checked={terms} onChange={(e) => setTerms(e.target.checked)} />
            <span>{t("acpAgents.confirmTerms")}</span>
          </label>
          <label className="acp-check">
            <input type="checkbox" checked={risk} onChange={(e) => setRisk(e.target.checked)} />
            <span>{t("acpAgents.confirmRisk")}</span>
          </label>
          <div className="ext-agent-actions">
            <Button size="sm" type="submit" variant="primary" why={!ready && t("whyOff.missing")} busy={save.isPending}>
              {t("acpAgents.save")}
            </Button>
            <Button size="sm" variant="ghost" onClick={close} disabled={save.isPending}>
              {t("acpAgents.cancel")}
            </Button>
          </div>
        </form>
      )}
    </Panel>
  );
}

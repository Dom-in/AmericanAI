import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Dialog } from "@/components/Dialog";
import { LoadProblem } from "@/components/LoadProblem";
import { Button, Switch } from "@/components/ui";
import { unaskedApi, type AbilityState, type GroupAnswer, type UnaskedView } from "@/lib/api-unasked";
import { queryKeys } from "@/lib/events";
import { GRANTS_KEY } from "@/lib/grants";
import { t } from "@/lib/i18n";
import { WithoutEffect } from "./WithoutEffect";

/** The first thing given makes their work use tools: what comes with it, and whether their AI can. */
export function ToolUse({ view: v }: { view: UnaskedView }) {
  // An outside program brings its own tools.
  if (v.outside_agent || v.standing !== "employed") return null;
  const warning = v.first_ai && v.first_ai.tools !== "yes" ? t(v.first_ai.tools === "no" ? "unasked.aiCannot" : "unasked.aiUnknown", { ai: v.first_ai.name, name: v.name }) : null;
  return (
    <>
      {!v.uses_tools && (
        <p>
          {t("unasked.basics")} {t("unasked.aiNeedsTools")}
        </p>
      )}
      {warning && <p className="note note-warn">{warning}</p>}
    </>
  );
}

/** Give an employee the abilities of one group or take them back. Each switch counts at once. */
export function ChangeAbilitiesDialog({ view, group, onClose }: { view: UnaskedView; group: GroupAnswer; onClose: () => void }) {
  const client = useQueryClient();
  const set = useMutation({
    mutationFn: (a: AbilityState) => unaskedApi.set(view.employee, a.ability, !a.on, view.without_effect.map((h) => h.tool)),
    // Also after an error: the switches then show what is stored.
    onSettled: () => Promise.all([GRANTS_KEY, queryKeys.org].map((queryKey) => client.invalidateQueries({ queryKey }))),
  });
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={t("unasked.changeTitle", { name: view.name, group: t(`unasked.group.${group.group}`) })}
      footer={
        <Button variant="primary" onClick={onClose}>
          {t("unasked.close")}
        </Button>
      }
    >
      <div className="stack">
        <WithoutEffect name={view.name} held={view.without_effect} />
        {group.abilities.map((a) => (
          <div key={a.ability} className="rule-switch">
            <Switch label={t(`unasked.ability.${a.ability}`)} checked={a.on} disabled={set.isPending || (!a.on && !a.company_allows)} onChange={() => set.mutate(a)} />
            {!a.company_allows && <p className="faint">{t("unasked.companyOffHint")}</p>}
          </div>
        ))}
        {group.group === "messages" && <p>{t("unasked.messagesHint")}</p>}
        <ToolUse view={view} />
        <p className="muted">{t("unasked.changeBody")}</p>
        {set.error && <LoadProblem compact error={set.error} title={t("unasked.changeFailed")} />}
      </div>
    </Dialog>
  );
}

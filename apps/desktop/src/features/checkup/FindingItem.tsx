import { useMutation } from "@tanstack/react-query";
import { Wrench } from "lucide-react";
import { useNavigate } from "react-router";
import { failText } from "@/components/LoadProblem";
import { Badge, Button } from "@/components/ui";
import { isNotConnected } from "@/lib/api";
import { checkupApi, type Finding } from "@/lib/api-checkup";
import { SEVERITY_TONE, fixRoute } from "@/lib/checkup";
import { t } from "@/lib/i18n";
import { toast } from "@/lib/toast";

/** One finding. Its title and explanation are the backend's plain-language text. `onApplied` runs after a fix changed something (the page checks again). */
export function FindingItem({ finding: f, onApplied }: { finding: Finding; onApplied?: () => void }) {
  const navigate = useNavigate();
  const route = fixRoute(f);
  const apply = useMutation({
    mutationFn: () => checkupApi.applyFix(f.fix!),
    onSuccess: (outcome) => {
      if (outcome.result === "navigate") {
        void navigate(outcome.route);
        return;
      }
      toast("success", t("checkup.fixApplied"), outcome.summary);
      onApplied?.();
    },
    onError: (e) => (isNotConnected(e) ? toast("info", t("safety.notAvailableYet"), failText(e)) : toast("error", t("checkup.fixFailed"), failText(e))),
  });
  return (
    <li className="stack">
      <div className="row-actions">
        <Badge tone={SEVERITY_TONE[f.severity]}>{t(`checkup.severity.${f.severity}`)}</Badge>
        {f.kind === "could_not_check" && <Badge tone="warn">{t("checkup.couldNotCheck")}</Badge>}
        <strong>{f.title}</strong>
        <span className="faint mono">{f.id}</span>
      </div>
      {f.explanation && <p>{f.explanation}</p>}
      {f.subject && <p className="faint">{t("checkup.about", { kind: f.subject.kind, name: f.subject.name ?? f.subject.id })}</p>}
      {f.details.length > 0 && (
        <ul className="plain-list faint selectable">
          {f.details.map((d) => (
            <li key={d}>{d}</li>
          ))}
        </ul>
      )}
      {f.fix && (
        <div>
          {route ? (
            <Button size="sm" onClick={() => navigate(route)}>
              {f.fix.label}
            </Button>
          ) : (
            <Button size="sm" icon={Wrench} busy={apply.isPending} onClick={() => apply.mutate()}>
              {f.fix.label}
            </Button>
          )}
        </div>
      )}
    </li>
  );
}

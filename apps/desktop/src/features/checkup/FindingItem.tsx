import { useMutation } from "@tanstack/react-query";
import { Wrench } from "lucide-react";
import { useNavigate } from "react-router";
import { failText } from "@/components/LoadProblem";
import { Button, Status } from "@/components/ui";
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
    <li className="checkup-item">
      <div className="checkup-item-text">
        <Status tone={f.kind === "could_not_check" ? "warn" : SEVERITY_TONE[f.severity]}>{f.kind === "could_not_check" ? t("checkup.couldNotCheck") : t(`checkup.severity.${f.severity}`)}</Status>
        <h3>{f.title}</h3>
        {f.explanation && <p>{f.explanation}</p>}
        <details>
          <summary>{t("checkupSimple.details")}</summary>
          <div className="checkup-item-details selectable">
            {f.subject && <p>{t("checkup.about", { kind: f.subject.kind, name: f.subject.name ?? f.subject.id })}</p>}
            {f.details.map((d) => (
              <p key={d}>{d}</p>
            ))}
            <p className="mono faint">{f.id}</p>
          </div>
        </details>
      </div>
      {f.fix &&
        (route ? (
          <Button onClick={() => navigate(route)}>{f.fix.label}</Button>
        ) : (
          <Button icon={Wrench} busy={apply.isPending} onClick={() => apply.mutate()}>
            {f.fix.label}
          </Button>
        ))}
    </li>
  );
}

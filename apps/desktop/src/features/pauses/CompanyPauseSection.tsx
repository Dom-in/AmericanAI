/** Pause for a company's heading, and the closed section with departments, held work and history. */
import { Disclosure } from "@/components/Disclosure";
import { Status } from "@/components/ui";
import type { Company } from "@/lib/api";
import { useT } from "@/lib/i18n";
import { activePauseFor } from "@/lib/pauses";
import { CompanyPausePanel } from "./CompanyPausePanel";
import { PauseButton } from "./PauseControls";
import { useActivePauses } from "./usePauses";

export function CompanyPauseButton({ company }: { company: Company }) {
  const active = useActivePauses(company.id);
  const scope = { kind: "company", id: company.id } as const;
  return <PauseButton size="md" scope={scope} name={company.name} active={activePauseFor(active.data, scope)} disabled={!active.data} />;
}

/** Closed, it still says when something is paused: a pause nobody remembers looks like a fault. */
export function CompanyPauseSection({ company }: { company: Company }) {
  const t = useT();
  const active = useActivePauses(company.id);
  const count = (active.data ?? []).filter((p) => p.resumed_at === null).length;
  return (
    <Disclosure title={t("pauses.title")} summary={count > 0 ? <Status tone="warn">{t("companyScreens.pausesActive", { count })}</Status> : t("companyScreens.pausesHint")}>
      <CompanyPausePanel company={company} />
    </Disclosure>
  );
}

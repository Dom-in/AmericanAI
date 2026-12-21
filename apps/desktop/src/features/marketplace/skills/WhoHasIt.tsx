/** Who has a downloaded official skill, with a way to take it away again. */
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, ErrorState, Skeleton } from "@/components/ui";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { toast } from "@/lib/toast";
import { DetailSection } from "../components";
import { marketKeys, skillMarketApi, type MarketItem, type SkillPlacement, type SkillTarget } from "./api";

export function WhoHasIt({ item }: { item: MarketItem }) {
  const t = useT();
  const client = useQueryClient();
  const skill = item.skill ?? "";
  const placements = useQuery({
    queryKey: marketKeys.placements(item.package_id),
    queryFn: () => skillMarketApi.placements(item.package_id, skill),
  });
  const refresh = () => {
    void client.invalidateQueries({ queryKey: queryKeys.extensions });
    void client.invalidateQueries({ queryKey: queryKeys.companies });
  };
  const take = useMutation({
    mutationFn: (v: { target: SkillTarget; who: string }) => skillMarketApi.removeFrom(item.package_id, skill, v.target),
    onSuccess: (_, v) => toast("success", t("officialSkills.takenFrom", { name: item.name, who: v.who })),
    onError: (err, v) => toast("error", t("officialSkills.notTaken", { name: item.name, who: v.who }), err.message),
    onSettled: refresh,
  });
  // Giving it to the company again reaches people hired since.
  const rest = useMutation({
    mutationFn: (v: { company: string; who: string }) => skillMarketApi.addTo(item.package_id, skill, { kind: "company", id: v.company }),
    onSuccess: (_, v) => toast("success", t("officialSkills.addedTo", { name: item.name, who: v.who })),
    onError: (err) => toast("error", t("officialSkills.notAdded", { name: item.name }), err.message),
    onSettled: refresh,
  });
  return (
    <DetailSection title={t("officialSkills.whoHasIt")}>
      {placements.error ? (
        <ErrorState compact error={placements.error} title={t("officialSkills.whoFailed")} onRetry={() => void placements.refetch()} />
      ) : !placements.data ? (
        <Skeleton lines={2} />
      ) : (
        <PlacementList
          name={item.name}
          placements={placements.data}
          busy={take.isPending || rest.isPending}
          onTake={(target, who) => take.mutate({ target, who })}
          onAddRest={(company, who) => rest.mutate({ company, who })}
        />
      )}
    </DetailSection>
  );
}

/** The list without loading: what the tests render. */
export function PlacementList({
  name,
  placements,
  busy,
  onTake,
  onAddRest,
}: {
  name: string;
  placements: SkillPlacement[];
  busy: boolean;
  onTake: (target: SkillTarget, who: string) => void;
  onAddRest: (companyId: string, who: string) => void;
}) {
  const t = useT();
  if (placements.length === 0) return <p className="muted">{t("officialSkills.nobody")}</p>;
  return (
    <ul className="skill-holders">
      {placements.map((p) => (
        <li key={p.company_id}>
          <div className="skill-holder">
            <span>
              <strong>{p.company_name}</strong> <span className="muted">{t("officialSkills.count", { have: p.employees.length, total: p.total_employees })}</span>
            </span>
            <span className="skill-source-actions">
              {p.whole_company && p.employees.length < p.total_employees && (
                <Button size="sm" disabled={busy} onClick={() => onAddRest(p.company_id, p.company_name)}>
                  {t("officialSkills.addRest")}
                </Button>
              )}
              <Button size="sm" disabled={busy} onClick={() => onTake({ kind: "company", id: p.company_id }, p.company_name)} aria-label={t("officialSkills.takeLabel", { name, who: p.company_name })}>
                {t("officialSkills.takeAll")}
              </Button>
            </span>
          </div>
          <ul>
            {p.employees.map((e) => (
              <li key={e.id} className="skill-holder">
                <span>{e.name}</span>
                <Button size="sm" variant="ghost" disabled={busy} onClick={() => onTake({ kind: "employee", id: e.id }, e.name)} aria-label={t("officialSkills.takeLabel", { name, who: e.name })}>
                  {t("officialSkills.take")}
                </Button>
              </li>
            ))}
          </ul>
        </li>
      ))}
    </ul>
  );
}

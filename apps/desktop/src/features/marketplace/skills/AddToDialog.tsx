/**
 * Give a downloaded official skill to one employee or to everybody in a
 * company. The backend assigns the skill and makes both grants; this only asks
 * who should have it.
 */
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { Dialog } from "@/components/Dialog";
import { Button, ErrorState, Field } from "@/components/ui";
import { queryKeys } from "@/lib/events";
import { useT } from "@/lib/i18n";
import { useCompanies, useOrgView } from "@/lib/queries";
import { toast } from "@/lib/toast";
import { skillMarketApi, type SkillTarget } from "./api";

/** The skill being given. */
export interface GiveSkill {
  packageId: string;
  skill: string;
  name: string;
}

export function AddToDialog({ give, onClose }: { give: GiveSkill; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const companies = useCompanies();
  const [kind, setKind] = useState<SkillTarget["kind"]>("employee");
  const [pickedCompany, setPickedCompany] = useState("");
  const [employeeId, setEmployeeId] = useState("");
  const list = companies.data ?? [];
  // With one company there is nothing to choose.
  const companyId = pickedCompany || (list.length === 1 ? (list[0]?.id ?? "") : "");
  const org = useOrgView(companyId || null);
  const staff = (org.data?.employees ?? []).map((row) => row.employee).filter((e) => e.status !== "retired");
  const person = staff.find((e) => e.id === employeeId);
  const target: SkillTarget | null = kind === "company" ? (companyId ? { kind, id: companyId } : null) : person ? { kind, id: person.id } : null;
  const who = kind === "company" ? list.find((c) => c.id === companyId)?.name : person?.name;
  const add = useMutation({
    mutationFn: (to: SkillTarget) => skillMarketApi.addTo(give.packageId, give.skill, to),
    onSuccess: () => {
      toast("success", t("officialSkills.addedTo", { name: give.name, who: who ?? "" }));
      onClose();
    },
    // A failure can come after a first step, so the lists are read again either way.
    onSettled: () => {
      void client.invalidateQueries({ queryKey: queryKeys.extensions });
      void client.invalidateQueries({ queryKey: queryKeys.companies });
    },
  });
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (target) add.mutate(target);
  };
  return (
    <Dialog
      open
      onClose={onClose}
      title={t("officialSkills.addTitle", { name: give.name })}
      description={t("officialSkills.addDescription")}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("officialSkills.notNow")}
          </Button>
          <Button variant="primary" type="submit" form="give-skill" busy={add.isPending} why={!target && t("whyOff.choose")}>
            {t("officialSkills.addConfirm")}
          </Button>
        </>
      }
    >
      <form id="give-skill" className="form" onSubmit={submit}>
        {companies.error && <ErrorState compact error={companies.error} title={t("officialSkills.companiesFailed")} />}
        {companies.data && list.length === 0 ? (
          <p>
            {t("officialSkills.noCompany")} <Link to="/companies">{t("officialSkills.makeCompany")}</Link>
          </p>
        ) : (
          <>
            <fieldset className="skill-who">
              <legend>{t("officialSkills.who")}</legend>
              {(["employee", "company"] as const).map((k) => (
                <label key={k} className="check-row">
                  <input type="radio" name="skill-target" checked={kind === k} onChange={() => setKind(k)} />
                  <span>{t(`officialSkills.target.${k}`)}</span>
                </label>
              ))}
            </fieldset>
            {list.length > 1 && (
              <Field label={t("officialSkills.company")}>
                {(p) => (
                  <select
                    className="input"
                    value={companyId}
                    onChange={(e) => {
                      setPickedCompany(e.target.value);
                      setEmployeeId("");
                    }}
                    {...p}
                  >
                    <option value="">{t("officialSkills.pickCompany")}</option>
                    {list.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
            )}
            {org.error && <ErrorState compact error={org.error} title={t("officialSkills.employeesFailed")} />}
            {kind === "employee" && org.data && staff.length === 0 && (
              <p>
                {t("officialSkills.noEmployees")} <Link to="/employees">{t("officialSkills.hire")}</Link>
              </p>
            )}
            {kind === "employee" && staff.length > 0 && (
              <Field label={t("officialSkills.employee")}>
                {(p) => (
                  <select className="input" value={employeeId} onChange={(e) => setEmployeeId(e.target.value)} {...p}>
                    <option value="">{t("officialSkills.pickEmployee")}</option>
                    {staff.map((e) => (
                      <option key={e.id} value={e.id}>
                        {e.title ? `${e.name} (${e.title})` : e.name}
                      </option>
                    ))}
                  </select>
                )}
              </Field>
            )}
            {kind === "company" && <p className="muted">{t("officialSkills.companyNote")}</p>}
          </>
        )}
        {add.error && <ErrorState compact error={add.error} title={t("officialSkills.notAdded", { name: give.name })} />}
      </form>
    </Dialog>
  );
}

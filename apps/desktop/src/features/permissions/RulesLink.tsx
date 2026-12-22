import { Link } from "react-router";
import { setCurrentCompanyId } from "@/lib/company";
import type { RuleGroup } from "@/lib/api-unasked";
import { t } from "@/lib/i18n";

/** The way to what one employee may do; with `change`, straight to the switches of that group. */
export function RulesLink({ companyId, person, change }: { companyId: string; person: { id: string; name: string }; change?: RuleGroup }) {
  return (
    <Link to={`/permissions?employee=${person.id}${change ? `&change=${change}` : ""}`} className="link-btn" onClick={() => setCurrentCompanyId(companyId)}>
      {t("unasked.choose", { name: person.name })}
    </Link>
  );
}

/** Beside "this will not reach": one way per person who was given nothing yet. */
export function RulesLinks({ companyId, people }: { companyId: string; people: readonly { id: string; name: string }[] }) {
  if (people.length === 0) return null;
  return (
    <p className="record-foot-hint record-foot-links">
      {people.map((p) => (
        <RulesLink key={p.id} companyId={companyId} person={p} change="messages" />
      ))}
    </p>
  );
}

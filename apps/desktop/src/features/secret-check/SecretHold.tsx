import { KeyRound } from "lucide-react";
import { toolLabel } from "@/features/hire-from-profile/logic";
import type { OutgoingHold } from "@/lib/api";
import { t as tt } from "@/lib/i18n";
import { foundText } from "./logic";
import "./secret-check.css";

/** Why a call is held: it would send out a secret. Says what kind and where to, never the secret. */
export function SecretHold({ hold, tool, name }: { hold: OutgoingHold; tool: string; name: string | null }) {
  const found = foundText(hold.kinds);
  const who = name ?? tt("secretCheck.anEmployee");
  return (
    <section className="secret-hold" aria-label={tt("secretCheck.title")}>
      <h3>
        <KeyRound size={16} aria-hidden />
        {tt("secretCheck.title")}
      </h3>
      <p>{found.length > 0 ? tt("secretCheck.body", { name: who, what: found.join(", ") }) : tt("secretCheck.bodyUnknown", { name: who })}</p>
      <dl>
        <dt>{tt("secretCheck.with")}</dt>
        <dd title={tool}>{toolLabel(tool)}</dd>
        <dt>{tt("secretCheck.to")}</dt>
        <dd className="selectable">{hold.destination ?? tt("secretCheck.toUnknown")}</dd>
      </dl>
      <p className="muted">
        {tt("secretCheck.advice", { name: who })} {tt("secretCheck.hidden")}
      </p>
    </section>
  );
}

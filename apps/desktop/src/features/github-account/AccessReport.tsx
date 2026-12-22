/** What a connected token reaches and may do, with the way to fix what is missing. */
import { Status, type Tone } from "@/components/ui";
import type { AccountAccess, RightState, TokenRight } from "@/lib/api-github-account";
import { formatDateTime } from "@/lib/format";
import { useT } from "@/lib/i18n";

const SHOWN = 6;
const TONE: Record<RightState, Tone> = { granted: "ok", missing: "danger", unknown: "neutral" };

/** True when the token needs a change on GitHub before employees can work with it. */
export function needsChange(access: AccountAccess): boolean {
  return access.repositories.length === 0 || access.rights.some((r) => r.state === "missing");
}

/** `forgejo`: the same report with Forgejo's words (its rights are token scopes). */
export function AccessReport({ access, provider = "github" }: { access: AccountAccess; provider?: "github" | "forgejo" }) {
  const t = useT();
  const ns = provider === "forgejo" ? "forgejoAccount" : "githubAccount";
  const names = access.repositories.slice(0, SHOWN).map((r) => r.full_name);
  const rest = access.repositories.length - names.length;
  const state = (right: TokenRight, s: RightState) => (s === "missing" ? t(`${ns}.fix.${right}`) : t(`githubAccount.state.${s}`));
  return (
    <div className="gh-report">
      <p className="field-hint">{t("githubAccount.checkedAt", { date: formatDateTime(access.checked_at) })}</p>
      <section>
        <h3>{t(`${ns}.reach`)}</h3>
        {names.length === 0 ? (
          <p role="alert">{t(`${ns}.reachNone`)}</p>
        ) : (
          <ul className="gh-repos">
            {names.map((name) => (
              <li key={name} className="mono selectable">
                {name}
              </li>
            ))}
            {(rest > 0 || access.more) && <li className="faint">{access.more ? t("githubAccount.reachMore") : t("githubAccount.reachRest", { count: rest })}</li>}
          </ul>
        )}
      </section>
      {access.tried_on && (
        <section>
          <h3>{t("githubAccount.rights")}</h3>
          <ul className="gh-rights">
            {access.rights.map(({ right, state: s }) => (
              <li key={right}>
                <span>{t(`${ns}.right.${right}`)}</span>
                <Status tone={TONE[s]}>{state(right, s)}</Status>
              </li>
            ))}
          </ul>
          <p className="field-hint">{t("githubAccount.triedOn", { name: access.tried_on })}</p>
        </section>
      )}
      {access.token_kind === "fine_grained" && <p className="field-hint">{t("githubAccount.checksNote")}</p>}
      {access.token_kind === "classic" && <p className="note note-warn">{t("githubAccount.classicNote")}</p>}
    </div>
  );
}

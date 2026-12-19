import { Link } from "react-router";
import { NAV_AREAS, ROADMAP, type NavArea } from "@/app/nav";
import { Badge, Page } from "@/components/ui";
import { t } from "@/lib/i18n";

/**
 * The honest state of an area that is not built yet: what it will do and which
 * phase delivers it. No sample data, no inert controls.
 */
export function PlannedPage({ area }: { area: NavArea }) {
  const phase = ROADMAP[area.phase];
  const Icon = area.icon;
  const samePhase = NAV_AREAS.filter((a) => a.phase === area.phase && a.id !== area.id);
  const live = NAV_AREAS.filter((a) => a.status === "live" && a.id !== "settings");

  return (
    <Page title={area.label}>
      <section className="planned">
        <div className="planned-mark">
          <Icon size={20} aria-hidden />
        </div>
        <div className="planned-body">
          <Badge tone="neutral">{t("planned.badge")}</Badge>
          <p className="planned-desc">{area.description}</p>
          {phase && (
            <dl className="dl planned-dl">
              <dt>{t("planned.deliveredIn")}</dt>
              <dd>{t("planned.phase", { number: phase.number, name: phase.name })}</dd>
              <dt>{t("planned.phaseCovers")}</dt>
              <dd>{phase.summary}</dd>
              {samePhase.length > 0 && (
                <>
                  <dt>{t("planned.arrivesWith")}</dt>
                  <dd>{samePhase.map((a) => a.label).join(", ")}</dd>
                </>
              )}
            </dl>
          )}
          <p className="muted">
            {t("planned.nothingShown")}{" "}
            {live.map((a, i) => (
              <span key={a.id}>
                {i > 0 && ", "}
                <Link to={a.path}>{a.label}</Link>
              </span>
            ))}
            .
          </p>
        </div>
      </section>
    </Page>
  );
}

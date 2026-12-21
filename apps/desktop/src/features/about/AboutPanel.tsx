import { Bug, ExternalLink, ScrollText } from "lucide-react";
import { useState } from "react";
import { NAV_AREAS } from "@/app/nav";
import { Disclosure } from "@/components/Disclosure";
import { Button, Panel } from "@/components/ui";
import type { SystemInfo } from "@/lib/api";
import { t } from "@/lib/i18n";
import { LicenceDialog } from "./LicenceDialog";
import { NoticesDialog } from "./NoticesDialog";
import { COMMERCIAL_LICENCE_URL, COPYRIGHT, LICENCE_NAME, logoRulesUrl, sourceUrl } from "./links";
import { ReportDialog } from "./ReportDialog";
import "./about.css";

/**
 * Settings > About. The copyright, the missing warranty, the licence and the way to the source code
 * are what the AGPL asks a program to show (sections 0, 5 and 13), so they are there also while the
 * version is not known. Checking for updates is in the Updates panel right above.
 */
export function AboutPanel({ system }: { system: SystemInfo | undefined }) {
  const [open, setOpen] = useState<"licence" | "notices" | "report" | null>(null);
  const close = () => setOpen(null);
  const version = system?.app_version ?? null;
  const debug = system?.debug_build ?? false;
  return (
    <Panel title={t("about.title")}>
      <div className="stack">
        <div>
          {version !== null && (
            <p className="about-version num">
              {t("settings.version", { version })}
              {debug ? ` ${t("settings.devBuild")}` : ""}
            </p>
          )}
          <p className="muted">{COPYRIGHT}</p>
        </div>
        <dl className="dl settings-dl">
          <dt>{t("about.licence")}</dt>
          <dd>
            {t("about.licenceText", { licence: LICENCE_NAME })}
            <p className="field-hint">{t("about.commercialHint")}</p>
          </dd>
          <dt>{t("about.warranty")}</dt>
          <dd>{t("about.warrantyText")}</dd>
        </dl>
        <div className="toolbar">
          <Button icon={Bug} onClick={() => setOpen("report")}>
            {t("reportProblem.title")}
          </Button>
          <WebButton href={sourceUrl(version, debug)} label={t("about.source")} />
          <Button icon={ScrollText} onClick={() => setOpen("licence")}>
            {t("about.readLicence")}
          </Button>
          <WebButton href={COMMERCIAL_LICENCE_URL} label={t("about.commercial")} />
          <Button icon={ScrollText} onClick={() => setOpen("notices")}>
            {t("about.notices")}
          </Button>
        </div>
        {system && (
          <Disclosure inline title={t("about.details")}>
            <dl className="dl settings-dl">
              <dt>{t("settings.runtime")}</dt>
              <dd className="num">
                Tauri {system.tauri_version} · {system.os} {system.arch}
              </dd>
              <dt>{t("settings.inThisBuild")}</dt>
              <dd>{areas("live")}</dd>
              {areas("planned") && (
                <>
                  <dt>{t("settings.planned")}</dt>
                  <dd className="muted">{areas("planned")}</dd>
                </>
              )}
            </dl>
          </Disclosure>
        )}
      </div>
      {open === "report" && <ReportDialog system={system} onClose={close} />}
      {open === "licence" && <LicenceDialog onClose={close} />}
      {open === "notices" && <NoticesDialog logoRules={logoRulesUrl(version, debug)} onClose={close} />}
    </Panel>
  );
}

const areas = (status: "live" | "planned") =>
  NAV_AREAS.filter((a) => a.status === status)
    .map((a) => a.label)
    .join(", ");

/** A link that looks like the buttons next to it; the app hands it to the system browser. */
function WebButton({ href, label }: { href: string; label: string }) {
  return (
    <a className="btn btn-secondary" href={href} target="_blank" rel="noreferrer noopener" aria-label={t("about.opensBrowser", { label })} title={href}>
      <ExternalLink size={14} aria-hidden />
      <span>{label}</span>
    </a>
  );
}

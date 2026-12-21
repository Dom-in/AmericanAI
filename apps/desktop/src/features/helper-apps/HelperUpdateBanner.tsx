/**
 * "Update available: Git 2.55 to 2.56": one line in the update banner's place,
 * shown when AmericanAI itself has nothing to say there. It leads to
 * Settings > Updates, where an update is one click; nothing updates from
 * here and nothing updates by itself.
 */
import { Download } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui";
import type { HelperApp } from "@/lib/api-helper-apps";
import { formatList, useT } from "@/lib/i18n";
import { usePreferenceState } from "@/lib/queries";
import { FOCUS_PROGRAMS } from "@/features/updates/VersionControl";
import { bannerApps, readLater, saveLater } from "./logic";
import { useAutoCheckHelperApps, useHelperApps } from "./useHelperApp";

export function HelperUpdateBanner({ hidden }: { hidden: boolean }) {
  const { preferences } = usePreferenceState();
  useAutoCheckHelperApps(preferences.auto_check_updates === true);
  const apps = useHelperApps(false);
  const [later, setLater] = useState(readLater);
  const navigate = useNavigate();
  const shown = hidden ? [] : bannerApps(apps.data ?? [], later);
  return <HelperUpdateBannerView apps={shown} onShow={() => navigate("/settings", { state: FOCUS_PROGRAMS })} onLater={() => setLater(saveLater(later, shown))} />;
}

/** Pure, so it can be rendered without a backend. */
export function HelperUpdateBannerView({ apps, onShow, onLater }: { apps: readonly HelperApp[]; onShow: () => void; onLater: () => void }) {
  const t = useT();
  const [first] = apps;
  if (first?.update.state !== "available") return null;
  const one = apps.length === 1;
  return (
    <div className="update-banner" data-tone="info" role="status">
      <Download size={16} aria-hidden />
      <p className="update-banner-text selectable">
        {one ? t("helperApps.updateAvailable", { app: first.name, from: first.update.from, to: first.update.to }) : t("helperApps.updatesAvailable", { apps: formatList(apps.map((a) => a.name)) })}
      </p>
      <div className="update-banner-actions">
        <Button size="sm" variant="primary" onClick={onShow}>
          {t(one ? "helperApps.showUpdate" : "helperApps.showUpdates")}
        </Button>
        <Button size="sm" variant="ghost" onClick={onLater}>
          {t("updateBar.later")}
        </Button>
      </div>
    </div>
  );
}

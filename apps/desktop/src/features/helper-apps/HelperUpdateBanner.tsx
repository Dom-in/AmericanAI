/**
 * "Claude Code 2.1.351 is available": one line in the update banner's place,
 * shown when AmericanAI itself has nothing to say there. It leads to
 * Settings > Updates, where the update is one click; nothing updates from
 * here and nothing updates by itself.
 */
import { Download } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { Button } from "@/components/ui";
import type { HelperApp } from "@/lib/api-helper-apps";
import { useT } from "@/lib/i18n";
import { usePreferenceState } from "@/lib/queries";
import { FOCUS_UPDATES } from "@/features/updates/VersionControl";
import { bannerApp, readLater, saveLater } from "./logic";
import { useAutoCheckHelperApps, useHelperApps } from "./useHelperApp";

export function HelperUpdateBanner({ hidden }: { hidden: boolean }) {
  const { preferences } = usePreferenceState();
  useAutoCheckHelperApps(preferences.auto_check_updates === true);
  const apps = useHelperApps(false);
  const [later, setLater] = useState(readLater);
  const navigate = useNavigate();
  const app = hidden ? null : bannerApp(apps.data ?? [], later);
  if (!app) return null;
  return <HelperUpdateBannerView app={app} onShow={() => navigate("/settings", { state: FOCUS_UPDATES })} onLater={() => setLater(saveLater(later, app))} />;
}

/** Pure, so it can be rendered without a backend. */
export function HelperUpdateBannerView({ app, onShow, onLater }: { app: HelperApp; onShow: () => void; onLater: () => void }) {
  const t = useT();
  if (app.update.state !== "available") return null;
  return (
    <div className="update-banner" data-tone="info" role="status">
      <Download size={16} aria-hidden />
      <p className="update-banner-text selectable">{t("helperApps.updateAvailable", { app: app.name, from: app.update.from, to: app.update.to })}</p>
      <div className="update-banner-actions">
        <Button size="sm" variant="primary" onClick={onShow}>
          {t("helperApps.showUpdate")}
        </Button>
        <Button size="sm" variant="ghost" onClick={onLater}>
          {t("updateBar.later")}
        </Button>
      </div>
    </div>
  );
}

import type { HelperApp } from "@/lib/api-helper-apps";
import { useT } from "@/lib/i18n";

/** Said before the click: Windows will ask for administrator permission, and whose program that is. */
export function AsksWindows({ app }: { app: HelperApp }) {
  const t = useT();
  return (
    <p className="helper-app-note">
      {t("helperApps.asksWindows", { app: app.name })}{" "}
      {app.signer ? t("helperApps.asksSigner", { publisher: app.publisher, signer: app.signer }) : t("helperApps.asksPublisher", { publisher: app.publisher })}{" "}
      {t("helperApps.closeFirst", { app: app.name })}
    </p>
  );
}

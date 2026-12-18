import { useEffect } from "react";
import { Route, Routes } from "react-router";
import { ErrorState } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { useBackendEvents, usePreferences, useSessionState } from "@/lib/queries";
import { LockScreen } from "./LockScreen";
import { AppShell } from "./AppShell";
import { applyAppearance } from "./appearance";
import { NAV_AREAS } from "./nav";
import { LIVE_ROUTES } from "./routes";
import { PlannedPage } from "@/features/planned/PlannedPage";
import { Monogram, Wordmark } from "@/components/Logo";
import { t, useLocale } from "@/lib/i18n";

export function App() {
  if (!hasBackend()) return <NoBackend />;
  return <ConnectedApp />;
}

function ConnectedApp() {
  // A language change remounts the screens so every text, memoised or not, is read again.
  const locale = useLocale();
  useBackendEvents();
  const preferences = usePreferences();
  const session = useSessionState();
  const theme = preferences.data?.theme;
  const accent = preferences.data?.accent;

  useEffect(() => {
    if (!theme || !accent) return;
    applyAppearance({ theme, accent });
    if (theme !== "system") return;
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => applyAppearance({ theme, accent });
    media.addEventListener("change", onChange);
    return () => media.removeEventListener("change", onChange);
  }, [theme, accent]);

  // While locked the backend refuses everything but signing in; show the lock screen instead of the app.
  if (session.data?.locked) return <LockScreen key={locale} state={session.data} />;

  return (
    <Routes key={locale}>
      <Route element={<AppShell />}>
        {LIVE_ROUTES.map((r) => (
          <Route key={r.path} path={r.path} element={r.element} />
        ))}
        {NAV_AREAS.filter((a) => a.status === "planned").map((a) => (
          <Route key={a.id} path={a.path} element={<PlannedPage area={a} />} />
        ))}
        <Route path="*" element={<NotFound />} />
      </Route>
    </Routes>
  );
}

function NotFound() {
  return (
    <div className="page-scroll">
      <div className="page">
        <ErrorState error={new Error(t("app.notFoundDetail"))} title={t("app.notFound")} />
      </div>
    </div>
  );
}

/** Shown when the UI is opened in a plain browser tab: there is no backend, and no data is faked. */
function NoBackend() {
  return (
    <div className="no-backend">
      <div className="brand">
        <Monogram size={28} />
        <Wordmark />
      </div>
      <h1>{t("app.noBackendTitle")}</h1>
      <p className="muted">
        {t("app.noBackendStart")} <span className="mono">pnpm tauri dev</span> {t("app.noBackendFrom")} <span className="mono">apps/desktop</span>.
      </p>
    </div>
  );
}

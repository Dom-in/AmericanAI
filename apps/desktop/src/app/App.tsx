import { MapPinOff } from "lucide-react";
import { Suspense, lazy, useEffect, useState } from "react";
import { Link, Navigate, Route, Routes, useNavigate } from "react-router";
import { EmptyState, Skeleton } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { useBackendEvents, useCompanies, usePreferences, useSessionState } from "@/lib/queries";
import { firstRunDone, shouldShowFirstRun } from "@/features/first-run/gate";
import { migrateFirstRunExtras } from "@/features/first-run/backend";
import { LifecycleHost } from "@/features/lifecycle/LifecycleHost";
import { WhatsNewHost } from "@/features/whatsnew/WhatsNew";
import { LockScreen } from "./LockScreen";
import { AppShell } from "./AppShell";
import { applyAppearance } from "./appearance";
import { CHAT_PATH, NAV_AREAS } from "./nav";
import { LIVE_ROUTES } from "./routes";
import { PlannedPage } from "@/features/planned/PlannedPage";
import { Monogram, Wordmark } from "@/components/Logo";
import { t, useLocale } from "@/lib/i18n";

// Shown once, on first launch: loaded only then, so it stays out of the startup bundle.
const FirstRunScreen = lazy(() => import("@/features/first-run/FirstRunScreen").then((m) => ({ default: m.FirstRunScreen })));

export function App() {
  if (!hasBackend()) return <NoBackend />;
  return (
    <>
      <ConnectedApp />
      <LifecycleHost />
    </>
  );
}

function ConnectedApp() {
  // A language change remounts the screens so every text, memoised or not, is read again.
  const locale = useLocale();
  useBackendEvents();
  const preferences = usePreferences();
  const session = useSessionState();
  const companies = useCompanies();
  const navigate = useNavigate();
  // Decided once, when the companies first load, so creating a company during setup does not end it.
  const [firstRun, setFirstRun] = useState<boolean | null>(null);
  const companyCount = companies.data?.length;
  useEffect(() => {
    if (firstRun === null && companyCount !== undefined) setFirstRun(shouldShowFirstRun(firstRunDone(), companyCount));
  }, [firstRun, companyCount]);
  // Once the backend answers (unlocked): move first-run choices an older build kept locally.
  const backendReady = companyCount !== undefined;
  useEffect(() => {
    if (backendReady) migrateFirstRunExtras();
  }, [backendReady]);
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

  // "What's new" after an update: only once signed in; during first-run setup it only stores the version.
  const inSetup = firstRun === true && !firstRunDone();
  return (
    <>
      {firstRun !== null && <WhatsNewHost screen={inSetup ? "setup" : "main"} />}
      <Routes key={locale}>
        <Route element={<AppShell />}>
          <Route
            path="/"
            element={
              firstRun === null && !companies.isError ? (
                <Skeleton />
              ) : firstRun && !firstRunDone() ? (
                // First launch with no company: the setup flow, until it is finished.
                <Suspense fallback={null}>
                  <FirstRunScreen
                    firstLaunch
                    onFinish={(path) => {
                      setFirstRun(false);
                      void navigate(path);
                    }}
                  />
                </Suspense>
              ) : (
                // The app opens in the chat.
                <Navigate to={CHAT_PATH} replace />
              )
            }
          />
          {LIVE_ROUTES.map((r) => (
            <Route key={r.path} path={r.path} element={r.element} />
          ))}
          {NAV_AREAS.filter((a) => a.status === "planned").map((a) => (
            <Route key={a.id} path={a.path} element={<PlannedPage area={a} />} />
          ))}
          <Route path="*" element={<NotFound />} />
        </Route>
      </Routes>
    </>
  );
}

/** An address that is no screen (an old link or pin): say so plainly, with one way on. */
function NotFound() {
  return (
    <div className="page-scroll">
      <div className="page">
        <EmptyState
          icon={MapPinOff}
          title={t("app.notFound")}
          actions={
            <Link to={CHAT_PATH} className="btn btn-primary">
              {t("app.notFoundBack")}
            </Link>
          }
        >
          <p>{t("app.notFoundDetail")}</p>
        </EmptyState>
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

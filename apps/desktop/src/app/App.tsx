import { useEffect } from "react";
import { Route, Routes } from "react-router";
import { ErrorState } from "@/components/ui";
import { hasBackend } from "@/lib/api";
import { useBackendEvents, usePreferences } from "@/lib/queries";
import { AppShell } from "./AppShell";
import { applyAppearance } from "./appearance";
import { NAV_AREAS } from "./nav";
import { LIVE_ROUTES } from "./routes";
import { PlannedPage } from "@/features/planned/PlannedPage";
import { Monogram, Wordmark } from "@/components/Logo";

export function App() {
  if (!hasBackend()) return <NoBackend />;
  return <ConnectedApp />;
}

function ConnectedApp() {
  useBackendEvents();
  const preferences = usePreferences();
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

  return (
    <Routes>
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
        <ErrorState error={new Error("This address does not match any area of the app.")} title="Page not found" />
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
      <h1>This interface runs inside the AmericanAI desktop app</h1>
      <p className="muted">
        It has no data of its own. Start the app with <span className="mono">pnpm tauri dev</span> from <span className="mono">apps/desktop</span>.
      </p>
    </div>
  );
}

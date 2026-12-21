/**
 * Screenshot harness, never shipped: renders the real AppShell with the update
 * store driven into one state by `?state=`, and `?theme=light|dark`. A plain
 * browser has no Tauri backend or updater, so the version, the found update and
 * its notes below are sample data for the screenshots.
 *
 *   pnpm exec vite --port 5230 --strictPort
 *   http://localhost:5230/dev/update-states.html?state=available&theme=dark
 */
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createRoot } from "react-dom/client";
import { MemoryRouter, Route, Routes } from "react-router";
import { AppShell } from "@/app/AppShell";
import { dispatchUpdate } from "@/features/updates/store";
import type { UpdateEvent } from "@/features/updates/machine";
import { queryKeys } from "@/lib/events";
import { initLocale } from "@/lib/i18n";
import { DEFAULT_PREFERENCES } from "@/lib/queries";
import "@/styles/tokens.css";
import "@/styles/base.css";
import "@/styles/components.css";
import "@/styles/shell.css";
import "@/styles/features.css";
import "@/styles/work.css";
import "@/styles/operations.css";
import "@/styles/teammap.css";
import "@/styles/today.css";

const params = new URLSearchParams(location.search);
const which = params.get("state") ?? "available";
document.documentElement.dataset.theme = params.get("theme") === "light" ? "light" : "dark";

const sample = {
  version: "0.1.2",
  date: "2026-12-30T10:00:00Z",
  notes: "Sample notes for the screenshot.\n\n- Update banner at the top of the window\n- Version control in the status bar\n- Real download progress and a restart that waits for running work",
};
const base = { current_version: "0.1.1", configured: true, not_configured_reason: null, endpoint_hosts: ["github.com"], can_install: true, downloaded: false };
const found: UpdateEvent[] = [
  { type: "checksOn", on: true },
  { type: "status", status: { ...base, available: sample } },
];
const MB = 1024 * 1024;
const ready: UpdateEvent[] = [...found, { type: "downloadStarted" }, { type: "downloadFinished", outcome: { status: "ready", version: "0.1.2", size_bytes: 41 * MB } }];
const STATES: Record<string, UpdateEvent[]> = {
  plain: [{ type: "status", status: { ...base, available: null } }],
  available: found,
  whatsnew: found,
  downloading: [...found, { type: "downloadStarted" }, { type: "progress", progress: { downloaded_bytes: 13.4 * MB, total_bytes: 41.2 * MB } }],
  "downloading-unknown": [...found, { type: "downloadStarted" }],
  ready: [...ready, { type: "restartDialog", open: false }],
  restart: ready,
  "restart-busy": ready,
  rejected: [...found, { type: "downloadStarted" }, { type: "downloadFinished", outcome: { status: "signature_rejected", version: "0.1.2", detail: "minisign: signature verification failed" } }],
  offline: [...found, { type: "downloadStarted" }, { type: "downloadFailed", message: "Checking for updates failed. Check the connection and retry.", code: "update.check_failed" }],
};

const client = new QueryClient({ defaultOptions: { queries: { retry: false, staleTime: Infinity, refetchOnMount: false, refetchOnWindowFocus: false } } });
client.setQueryData(queryKeys.system, { app_version: "0.1.1", debug_build: false });
client.setQueryData(queryKeys.companyList, [{ id: "sample-company", name: "Sample company" }]);
// Settings > Updates: automatic checks on (the "checks off" case is covered by the unit tests).
client.setQueryData(queryKeys.settings, { ...DEFAULT_PREFERENCES, auto_check_updates: true });
client.setQueryData(queryKeys.workCounts, { working: which === "restart-busy" ? 2 : 0, pending_approvals: 0, reviewing_tasks: 0, blocked_tasks: 0, waiting_runs: 0 });

void initLocale().then(() => {
  for (const e of STATES[which] ?? []) dispatchUpdate(e);
  createRoot(document.getElementById("root")!).render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <Routes>
          <Route element={<AppShell />}>
            <Route index element={<p className="muted" style={{ padding: 24 }}>Harness: no backend in a plain browser.</p>} />
          </Route>
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  if (which === "whatsnew") setTimeout(() => [...document.querySelectorAll<HTMLButtonElement>(".update-banner button")].find((b) => b.textContent === "What's new")?.click(), 500);
});

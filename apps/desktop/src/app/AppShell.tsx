import { OctagonX } from "lucide-react";
import { useCallback, useMemo, useState } from "react";
import { Outlet, useNavigate } from "react-router";
import { ConfirmDialog } from "@/components/Dialog";
import { Toasts } from "@/components/Toasts";
import { Button } from "@/components/ui";
import { useEmergencyStop, usePreferenceState, useSetEmergencyStop } from "@/lib/queries";
import { useAppActions } from "./actions";
import { AuditBanner } from "./AuditBanner";
import { CommandPalette } from "./CommandPalette";
import { useShortcuts } from "./shortcuts";
import { Sidebar } from "./Sidebar";
import { StatusBar } from "./StatusBar";
import { TitleBar } from "./TitleBar";

export function AppShell() {
  const navigate = useNavigate();
  const { preferences, update } = usePreferenceState();
  const actions = useAppActions();
  const stop = useEmergencyStop();
  const setStop = useSetEmergencyStop();
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [confirmResume, setConfirmResume] = useState(false);

  const engaged = stop.data?.engaged ?? false;
  const toggleSidebar = useCallback(() => update({ nav_collapsed: !preferences.nav_collapsed }), [update, preferences.nav_collapsed]);
  // Engaging is immediate by design; releasing asks first.
  const engageStop = useCallback(() => setStop.mutate(true), [setStop]);
  const requestResume = useCallback(() => setConfirmResume(true), []);

  const shortcuts = useMemo(
    () => [
      { combo: "Ctrl+K", description: "Command palette", run: () => setPaletteOpen((o) => !o) },
      { combo: "Ctrl+N", description: "New conversation", run: () => void actions.newConversation() },
      { combo: "Ctrl+B", description: "Show or hide the section list", run: toggleSidebar },
      { combo: "Ctrl+,", description: "Settings", run: () => navigate("/settings") },
      { combo: "Ctrl+Shift+E", description: "Emergency stop", run: engageStop },
    ],
    [actions, toggleSidebar, navigate, engageStop],
  );
  useShortcuts(shortcuts);

  return (
    <div className="app" data-stopped={engaged || undefined}>
      <TitleBar
        onOpenPalette={() => setPaletteOpen(true)}
        stopState={stop.data}
        stopPending={setStop.isPending}
        onEngageStop={engageStop}
        onRequestResume={requestResume}
      />
      <div className="app-body">
        <Sidebar collapsed={preferences.nav_collapsed} onToggle={toggleSidebar} pinned={preferences.pinned} onPinnedChange={(pinned) => update({ pinned })} />
        <main className="app-main">
          {engaged && (
            <div className="stop-banner" role="alert">
              <OctagonX size={16} aria-hidden />
              <div>
                <strong>Emergency stop is engaged.</strong> No model requests are being sent and no tools run. Replies that were generating have been halted; employees that were working are paused.
              </div>
              <Button size="sm" onClick={requestResume}>
                Release stop
              </Button>
            </div>
          )}
          <AuditBanner />
          <div className="app-content">
            <Outlet />
          </div>
        </main>
      </div>
      <StatusBar />
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        stopEngaged={engaged}
        onEngageStop={engageStop}
        onRequestResume={requestResume}
        onToggleSidebar={toggleSidebar}
      />
      <ConfirmDialog
        open={confirmResume}
        onClose={() => setConfirmResume(false)}
        onConfirm={() => setStop.mutate(false, { onSettled: () => setConfirmResume(false) })}
        title="Release the emergency stop?"
        confirmLabel="Release stop"
        busy={setStop.isPending}
      >
        <p>Model requests and tools will be allowed again. Replies that were halted are not restarted; you can regenerate them from the conversation. Paused employees continue when you resume them from Agents.</p>
      </ConfirmDialog>
      <Toasts />
    </div>
  );
}

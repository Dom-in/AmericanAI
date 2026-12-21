import { OctagonX } from "lucide-react";
import { useCallback, useEffect, useMemo, useState, type MouseEvent } from "react";
import { Outlet, useNavigate } from "react-router";
import { Announcer } from "@/components/Announcer";
import { ConfirmDialog } from "@/components/Dialog";
import { Toasts } from "@/components/Toasts";
import { PrereqPopup } from "@/features/prereq-popup/PrereqPopup";
import { SpeakingBar } from "@/features/voice/SpeakingBar";
import { UpdateBanner } from "@/features/updates/UpdateBanner";
import { prereqApi } from "@/lib/api-prereqs";
import { Button } from "@/components/ui";
import { focusProgrammatically } from "@/lib/focusReturn";
import { StopNotSaved } from "@/features/emergency-stop/StopNotSaved";
import { useEmergencyStop, usePreferenceState, useSetEmergencyStop } from "@/lib/queries";
import { onAskReleaseStop } from "@/lib/refusals";
import { useAppActions } from "./actions";
import { AuditBanner } from "./AuditBanner";
import { CommandPalette } from "./CommandPalette";
import { useIdleLock } from "./idle";
import { useRouteFocus } from "./routeFocus";
import { useNotifyFocus } from "@/lib/notifyFocus";
import { ShortcutSheet } from "./ShortcutSheet";
import { useChords, useShortcuts } from "./shortcuts";
import { Sidebar } from "./Sidebar";
import { StatusBar } from "./StatusBar";
import { TitleBar } from "./TitleBar";
import { useT } from "@/lib/i18n";

/** Moves focus to the page heading (or the main region) without changing the URL hash. */
function skipToMain(e: MouseEvent<HTMLAnchorElement>) {
  e.preventDefault();
  const main = document.getElementById("main");
  const target = main?.querySelector<HTMLElement>("h1") ?? main;
  if (target) focusProgrammatically(target);
}

export function AppShell() {
  const t = useT();
  const navigate = useNavigate();
  const { preferences, update } = usePreferenceState();
  const actions = useAppActions();
  const stop = useEmergencyStop();
  const setStop = useSetEmergencyStop();
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [confirmResume, setConfirmResume] = useState(false);
  const [sheetOpen, setSheetOpen] = useState(false);
  useIdleLock();
  useRouteFocus("main");
  useNotifyFocus();

  const engaged = stop.data?.engaged ?? false;
  const toggleSidebar = useCallback(() => update({ nav_collapsed: !preferences.nav_collapsed }), [update, preferences.nav_collapsed]);
  // Engaging is immediate by design; releasing asks first.
  const engageStop = useCallback(() => setStop.mutate(true), [setStop]);
  const requestResume = useCallback(() => setConfirmResume(true), []);
  useEffect(() => onAskReleaseStop(requestResume), [requestResume]);

  const shortcuts = useMemo(
    () => [
      { combo: "Ctrl+K", description: t("app.cmdPalette"), run: () => setPaletteOpen((o) => !o) },
      { combo: "Ctrl+/", description: t("app.shortcutsTitle"), run: () => setSheetOpen((o) => !o) },
      { combo: "Shift+?", description: t("app.shortcutsTitle"), run: () => setSheetOpen(true) },
      { combo: "Ctrl+N", description: t("app.newConversation"), run: actions.writeToSomeone },
      { combo: "Ctrl+B", description: t("app.toggleSectionList"), run: toggleSidebar },
      { combo: "Ctrl+,", description: t("app.settings"), run: () => navigate("/settings") },
      { combo: "Ctrl+Shift+E", description: t("app.emergencyStop"), run: engageStop, inDialogs: true },
    ],
    [actions, toggleSidebar, navigate, engageStop, t],
  );
  useShortcuts(shortcuts);
  useChords(navigate);

  return (
    <div className="app" data-stopped={engaged || undefined}>
      <a href="#main" className="skip-link" onClick={skipToMain}>
        {t("app.skipToContent")}
      </a>
      <TitleBar
        onOpenPalette={() => setPaletteOpen(true)}
        stopState={stop.data}
        stopPending={setStop.isPending}
        onEngageStop={engageStop}
        onRequestResume={requestResume}
      />
      <div className="app-body">
        <Sidebar
          collapsed={preferences.nav_collapsed}
          onToggle={toggleSidebar}
          showAll={preferences.show_all_features}
          onShowAllChange={(show_all_features) => update({ show_all_features })}
          pinned={preferences.pinned}
          onPinnedChange={(pinned) => update({ pinned })}
          onOpenSearch={() => setPaletteOpen(true)}
        />
        <main className="app-main" id="main">
          {engaged && (
            <div className="stop-banner">
              <OctagonX size={16} aria-hidden />
              <div>
                <strong>{t("app.stopEngaged")}</strong> {t("app.stopEngagedDetail")}
                <StopNotSaved state={stop.data} />
              </div>
              <Button size="sm" onClick={requestResume}>
                {t("app.releaseStop")}
              </Button>
            </div>
          )}
          <AuditBanner />
          <UpdateBanner />
          <div className="app-content">
            <Outlet />
          </div>
          <SpeakingBar />
        </main>
      </div>
      <StatusBar showAll={preferences.show_all_features} />
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        stopEngaged={engaged}
        onEngageStop={engageStop}
        onRequestResume={requestResume}
        onToggleSidebar={toggleSidebar}
        onShowShortcuts={() => setSheetOpen(true)}
      />
      <ShortcutSheet open={sheetOpen} onClose={() => setSheetOpen(false)} />
      <ConfirmDialog
        open={confirmResume}
        onClose={() => setConfirmResume(false)}
        onConfirm={() => setStop.mutate(false, { onSettled: () => setConfirmResume(false) })}
        title={t("app.releaseStopTitle")}
        confirmLabel={t("app.releaseStop")}
        busy={setStop.isPending}
      >
        <p>{t("app.releaseStopBody")}</p>
      </ConfirmDialog>
      <Toasts />
      <PrereqPopup api={prereqApi} onError={(e) => console.warn("prereq popup", e)} />
      <Announcer />
    </div>
  );
}

import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, OctagonX, Search, Square, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Monogram, Wordmark } from "@/components/Logo";
import { Kbd, cx } from "@/components/ui";
import type { EmergencyStopState } from "@/lib/api";
import { toast } from "@/lib/toast";
import { NotificationBell } from "./NotificationBell";
import { t, useT } from "@/lib/i18n";

interface Props {
  onOpenPalette: () => void;
  /** Receives the element the open screen may fill (see titleBarSlot.tsx). */
  slotRef: (el: HTMLElement | null) => void;
  stopState: EmergencyStopState | undefined;
  stopPending: boolean;
  onEngageStop: () => void;
  onRequestResume: () => void;
}

/** Custom Windows 11 title bar: brand, the open screen's tabs, command search, the STOP control and window controls. */
export function TitleBar({ onOpenPalette, slotRef, stopState, stopPending, onEngageStop, onRequestResume }: Props) {
  useT();
  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
        <Monogram size={18} />
        <Wordmark />
      </div>
      <div className="titlebar-slot" ref={slotRef} data-tauri-drag-region />
      <div className="titlebar-center" data-tauri-drag-region>
        <button type="button" className="palette-trigger" onClick={onOpenPalette} aria-keyshortcuts="Control+K" aria-label={t("app.searchOrRun")} title={`${t("app.searchOrRun")} (Ctrl+K)`}>
          <Search size={15} aria-hidden />
          <span>{t("app.search")}</span>
          <Kbd>Ctrl+K</Kbd>
        </button>
      </div>
      <div className="titlebar-end" data-tauri-drag-region>
        <NotificationBell />
        <StopControl state={stopState} pending={stopPending} onEngage={onEngageStop} onRequestResume={onRequestResume} />
        <WindowControls />
      </div>
    </header>
  );
}

function StopControl({ state, pending, onEngage, onRequestResume }: { state: EmergencyStopState | undefined; pending: boolean; onEngage: () => void; onRequestResume: () => void }) {
  const engaged = state?.engaged ?? false;
  return (
    <button
      type="button"
      className={cx("stop-control", engaged && "is-engaged")}
      // An action label, not a toggle: "Stop" engages; while engaged the button releases.
      aria-label={engaged ? t("app.stopAriaEngaged") : t("app.stopAria")}
      aria-keyshortcuts={engaged ? undefined : "Control+Shift+E"}
      disabled={pending || state === undefined}
      onClick={engaged ? onRequestResume : onEngage}
      title={engaged ? t("app.stopTitleEngaged") : `${t("app.stopTitle")} (Ctrl+Shift+E)`}
    >
      <OctagonX size={14} aria-hidden />
      <span>{engaged ? t("app.stopped") : t("app.stop")}</span>
      {engaged && <span className="stop-control-sub">{t("app.release")}</span>}
    </button>
  );
}

function WindowControls() {
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    const win = getCurrentWindow();
    let disposed = false;
    let off: (() => void) | undefined;
    const sync = () => void win.isMaximized().then((m) => !disposed && setMaximized(m)).catch(() => undefined);
    sync();
    void win.onResized(sync).then((unlisten) => (disposed ? unlisten() : (off = unlisten)));
    return () => {
      disposed = true;
      off?.();
    };
  }, []);

  const run = (action: () => Promise<void>) => () => void action().catch((e: unknown) => toast("error", t("app.windowActionFailed"), String(e)));
  const win = getCurrentWindow();
  return (
    <div className="window-controls">
      <button type="button" className="window-btn" aria-label={t("app.minimize")} onClick={run(() => win.minimize())}>
        <Minus size={15} aria-hidden />
      </button>
      <button type="button" className="window-btn" aria-label={maximized ? t("app.restore") : t("app.maximize")} onClick={run(() => win.toggleMaximize())}>
        {maximized ? <Copy size={12} aria-hidden className="flip-x" /> : <Square size={12} aria-hidden />}
      </button>
      <button type="button" className="window-btn window-btn-close" aria-label={t("common.close")} onClick={run(() => win.close())}>
        <X size={16} aria-hidden />
      </button>
    </div>
  );
}

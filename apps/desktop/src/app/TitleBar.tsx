import { getCurrentWindow } from "@tauri-apps/api/window";
import { Copy, Minus, OctagonX, Search, Square, X } from "lucide-react";
import { useEffect, useState } from "react";
import { Monogram, Wordmark } from "@/components/Logo";
import { Kbd, cx } from "@/components/ui";
import type { EmergencyStopState } from "@/lib/api";
import { toast } from "@/lib/toast";
import { NotificationBell } from "./NotificationBell";

interface Props {
  onOpenPalette: () => void;
  stopState: EmergencyStopState | undefined;
  stopPending: boolean;
  onEngageStop: () => void;
  onRequestResume: () => void;
}

/** Custom Windows 11 title bar: brand, command search, the STOP control and window controls. */
export function TitleBar({ onOpenPalette, stopState, stopPending, onEngageStop, onRequestResume }: Props) {
  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-brand" data-tauri-drag-region>
        <Monogram size={18} />
        <Wordmark />
      </div>
      <div className="titlebar-center" data-tauri-drag-region>
        <button type="button" className="palette-trigger" onClick={onOpenPalette} aria-label="Search and run commands">
          <Search size={13} aria-hidden />
          <span>Search or run a command</span>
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
      aria-pressed={engaged}
      disabled={pending || state === undefined}
      onClick={engaged ? onRequestResume : onEngage}
      title={engaged ? "Emergency stop is engaged. Click to release." : "Halt all model activity immediately (Ctrl+Shift+E)"}
    >
      <OctagonX size={14} aria-hidden />
      <span>{engaged ? "Stopped" : "Stop"}</span>
      {engaged && <span className="stop-control-sub">Release</span>}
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

  const run = (action: () => Promise<void>) => () => void action().catch((e: unknown) => toast("error", "Window action failed", String(e)));
  const win = getCurrentWindow();
  return (
    <div className="window-controls">
      <button type="button" className="window-btn" aria-label="Minimize" onClick={run(() => win.minimize())}>
        <Minus size={15} aria-hidden />
      </button>
      <button type="button" className="window-btn" aria-label={maximized ? "Restore" : "Maximize"} onClick={run(() => win.toggleMaximize())}>
        {maximized ? <Copy size={12} aria-hidden className="flip-x" /> : <Square size={12} aria-hidden />}
      </button>
      <button type="button" className="window-btn window-btn-close" aria-label="Close" onClick={run(() => win.close())}>
        <X size={16} aria-hidden />
      </button>
    </div>
  );
}

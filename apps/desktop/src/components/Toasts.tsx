import { CircleAlert, CircleCheck, Info, X } from "lucide-react";
import { dismissToast, useToasts } from "@/lib/toast";
import { cx } from "./ui";

const ICON = { info: Info, success: CircleCheck, error: CircleAlert } as const;

export function Toasts() {
  const toasts = useToasts();
  return (
    <div className="toasts" aria-live="polite" aria-relevant="additions">
      {toasts.map((t) => {
        const Icon = ICON[t.tone];
        return (
          <div key={t.id} className={cx("toast", `toast-${t.tone}`)} role={t.tone === "error" ? "alert" : "status"}>
            <Icon size={15} aria-hidden className="toast-icon" />
            <div className="toast-text selectable">
              <strong>{t.title}</strong>
              {t.detail && <p>{t.detail}</p>}
            </div>
            <button type="button" className="icon-btn" aria-label="Dismiss" onClick={() => dismissToast(t.id)}>
              <X size={13} aria-hidden />
            </button>
          </div>
        );
      })}
    </div>
  );
}

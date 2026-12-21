import { CircleAlert, CircleCheck, Info, X } from "lucide-react";
import type { FocusEvent } from "react";
import { dismissToast, pauseToasts, resumeToasts, useToasts, type Toast } from "@/lib/toast";
import { refusedBy } from "@/lib/refusals";
import { BackendReason, RawDetail } from "./BackendReason";
import { failText } from "./LoadProblem";
import { RefusalStep } from "./Refusal";
import { cx } from "./ui";
import { t as tt } from "@/lib/i18n";

const ICON = { info: Info, success: CircleCheck, error: CircleAlert } as const;

function ToastItem({ t }: { t: Toast }) {
  const Icon = ICON[t.tone];
  const refused = refusedBy(t.error);
  return (
    <div className={cx("toast", `toast-${t.tone}`)}>
      <Icon size={15} aria-hidden className="toast-icon" />
      <div className="toast-text selectable">
        <strong>{t.title}</strong>
        {t.error ? (
          <p>
            {failText(t.error)}
            <RawDetail detail={refused?.detail} />
          </p>
        ) : t.detail && <p>{t.tone === "error" ? <BackendReason text={t.detail} /> : t.detail}</p>}
        <RefusalStep error={t.error} onGo={() => dismissToast(t.id)} />
      </div>
      <button type="button" className="icon-btn" aria-label={tt("ui.dismissToast", { title: t.title })} title={tt("ui.dismiss")} onClick={() => dismissToast(t.id)}>
        <X size={13} aria-hidden />
      </button>
    </div>
  );
}

/**
 * Two persistent live regions: confirmations are polite, errors are alerts. The items
 * carry no role of their own, so each toast is announced once. Countdowns pause while
 * the pointer or keyboard focus is on the toasts; errors stay until dismissed.
 */
export function Toasts() {
  const toasts = useToasts();
  const onBlur = (e: FocusEvent<HTMLDivElement>) => {
    if (!e.currentTarget.contains(e.relatedTarget as Node | null)) resumeToasts();
  };
  return (
    <div className="toasts" onMouseEnter={pauseToasts} onMouseLeave={(e) => !e.currentTarget.contains(document.activeElement) && resumeToasts()} onFocus={pauseToasts} onBlur={onBlur}>
      <div className="toasts-region" aria-live="polite" aria-relevant="additions">
        {toasts.filter((t) => t.tone !== "error").map((t) => (
          <ToastItem key={t.id} t={t} />
        ))}
      </div>
      <div className="toasts-region" role="alert" aria-relevant="additions">
        {toasts.filter((t) => t.tone === "error").map((t) => (
          <ToastItem key={t.id} t={t} />
        ))}
      </div>
    </div>
  );
}

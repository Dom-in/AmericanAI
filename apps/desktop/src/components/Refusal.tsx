/** What stops the owner, what to do, and the one button that opens the place where it is done. */
import { CircleAlert } from "lucide-react";
import { Link, useInRouterContext, useLocation } from "react-router";
import { errorText } from "@/lib/i18n/errors";
import { useT } from "@/lib/i18n";
import { askReleaseStop, refusedBy, showCompanyOf, stepFor, type About, type Step } from "@/lib/refusals";
import { RawDetail } from "./BackendReason";
import "./refusal.css";

/** The button for `error`; nothing when no single place puts it right. */
export function RefusalStep({ error, onGo }: { error: unknown; onGo?: () => void }) {
  const found = stepFor(error);
  return found && <StepButton step={found.step} about={found.about} onGo={onGo} />;
}

export function StepButton({ step, about = {}, onGo }: { step: Step; about?: About; onGo?: () => void }) {
  // Error screens can stand outside the router: no link there.
  const routed = useInRouterContext();
  const t = useT();
  if (step.to === null)
    return (
      <button
        type="button"
        className="btn btn-secondary btn-sm refusal-step"
        onClick={() => {
          askReleaseStop();
          onGo?.();
        }}
      >
        <span>{t(step.label)}</span>
      </button>
    );
  return routed ? <StepLink to={step.to} label={t(step.label)} about={about} onGo={onGo} /> : null;
}

function StepLink({ to, label, about, onGo }: { to: string; label: string; about: About; onGo?: () => void }) {
  const here = useLocation();
  // Already there: a button that leads nowhere is worse than none.
  if (to === here.pathname + here.search) return null;
  return (
    <Link
      to={to}
      className="btn btn-secondary btn-sm refusal-step"
      onClick={() => {
        showCompanyOf(about);
        onGo?.();
      }}
    >
      <span>{label}</span>
    </Link>
  );
}

/** A refusal known before anything was pressed, such as what still holds a task. */
export function RefusalNotice({ error, title }: { error: unknown; title: string }) {
  const t = useT();
  const refused = refusedBy(error);
  if (!refused) return null;
  return (
    <div className="refusal-notice" role="status">
      <CircleAlert size={16} aria-hidden />
      <div className="refusal-body">
        <strong>{title}</strong>
        <p>
          {errorText(error, t)}
          <RawDetail detail={refused.detail} />
        </p>
      </div>
      <RefusalStep error={error} />
    </div>
  );
}

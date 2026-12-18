import { Clock } from "lucide-react";
import { isNotConnected } from "@/lib/api";
import { errorText } from "@/lib/i18n/errors";
import { t } from "@/lib/i18n";
import { EmptyState, ErrorState } from "./ui";

/**
 * A failed load. A command whose subsystem is not wired yet (`not_connected`) is
 * shown plainly as "not available yet", never with stand-in data; anything else
 * is an error.
 */
export function LoadProblem({ error, title, onRetry, compact }: { error: unknown; title: string; onRetry?: () => void; compact?: boolean }) {
  if (isNotConnected(error))
    return (
      <EmptyState icon={Clock} title={t("safety.notAvailableYet")} compact={compact}>
        <p>{errorText(error, t)}</p>
      </EmptyState>
    );
  return <ErrorState error={error} title={title} onRetry={onRetry} compact={compact} />;
}

/** An action's failure as one translated line, for toasts. */
export const failText = (error: unknown) => errorText(error, t);

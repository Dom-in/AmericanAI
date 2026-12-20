import { useState, type ReactNode } from "react";
import { t } from "@/lib/i18n";

interface Props {
  /** What is inside, in plain words. Defaults to "More options". */
  label?: string;
  /** Starts open: use it when something inside already has a value the owner should see. */
  startOpen?: boolean;
  children: ReactNode;
}

/**
 * Rarely used controls, one click away. A native <details>, so the keyboard, find in page and
 * screen readers work as usual. Nothing that has to be seen before a decision belongs in here.
 */
export function MoreOptions({ label, startOpen = false, children }: Props) {
  const [open, setOpen] = useState(startOpen);
  return (
    <details className="more-options" open={open} onToggle={(e) => setOpen(e.currentTarget.open)}>
      <summary>{label ?? t("tasks.moreOptions")}</summary>
      <div className="more-options-body">{children}</div>
    </details>
  );
}

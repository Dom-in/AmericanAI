import { ChevronRight, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { cx } from "@/components/ui";
import "./runs.css";

interface WorkLineProps {
  icon?: LucideIcon;
  /** Tone class of the icon, e.g. "tone-ok". */
  iconClass?: string;
  /** The line's text. It is cut off at the end when there is no room. */
  children: ReactNode;
  /** Quiet facts after the text (state, duration); never cut off. */
  meta?: ReactNode;
  /** What the line opens to. Without it the line is plain text. */
  body?: ReactNode;
  /** Open to begin with, or opened and closed by the caller when this changes. */
  open?: boolean;
  className?: string;
}

/**
 * One piece of work as a single quiet line that opens to its details. Only an
 * opened line becomes a block. Used by the run transcript and by the chat.
 */
export function WorkLine({ icon: Icon, iconClass, children, meta, body, open = false, className }: WorkLineProps) {
  const line = (
    <>
      {Icon && <Icon size={14} aria-hidden className={cx("work-line-icon", iconClass ?? "faint")} />}
      <span className="work-line-text">{children}</span>
      {meta != null && <span className="work-line-meta faint">{meta}</span>}
    </>
  );
  if (body == null) return <p className={cx("work-line work-line-row", className)}>{line}</p>;
  return (
    <details className={cx("work-line", className)} open={open}>
      <summary className="work-line-row">
        {line}
        <ChevronRight size={14} aria-hidden className="work-line-chevron" />
      </summary>
      <div className="work-line-body">{body}</div>
    </details>
  );
}

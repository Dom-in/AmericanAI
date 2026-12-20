/**
 * The shared list row: a leading mark, a title with a meta line, a trailing status or time, and
 * actions that appear on hover or focus. It replaces the per-feature "row with title, meta and
 * actions" classes; screens compose rows inside a `List`.
 *
 * When the row has `to` or `onSelect`, the title area is the one interactive target, and the
 * actions sit beside it (never inside it), so there is no button nested in a link.
 */
import type { ReactNode } from "react";
import { Link } from "react-router";
import { cx, type Tone } from "./ui";

export function List({ label, children, className, divided = true }: { label?: string; children: ReactNode; className?: string; divided?: boolean }) {
  return (
    <ul className={cx("list", divided && "list-divided", className)} aria-label={label}>
      {children}
    </ul>
  );
}

export interface ListRowProps {
  title: ReactNode;
  /** Second line: who, where, when. Keep it short; it truncates. */
  meta?: ReactNode;
  /** Avatar, status mark or icon before the title. */
  leading?: ReactNode;
  /** Status, count or time after the title. Always visible. */
  trailing?: ReactNode;
  /** Buttons for this row. Shown on hover and keyboard focus; always shown on touch screens. */
  actions?: ReactNode;
  /** Makes the row a link. */
  to?: string;
  /** Makes the row a button (for selecting it in a split view). Ignored when `to` is set. */
  onSelect?: () => void;
  /** The row is the one shown in the detail pane. */
  selected?: boolean;
  /** A thin tone mark at the row's leading edge, for rows that need attention. */
  tone?: Exclude<Tone, "neutral">;
  dim?: boolean;
  className?: string;
}

export function ListRow({ title, meta, leading, trailing, actions, to, onSelect, selected, tone, dim, className }: ListRowProps) {
  const content = (
    <>
      {leading && <span className="list-row-leading">{leading}</span>}
      <span className="list-row-text">
        <span className="list-row-title">{title}</span>
        {meta && <span className="list-row-meta">{meta}</span>}
      </span>
      {trailing && <span className="list-row-trailing">{trailing}</span>}
    </>
  );
  const main = to ? (
    <Link to={to} className="list-row-main" aria-current={selected ? "true" : undefined}>
      {content}
    </Link>
  ) : onSelect ? (
    <button type="button" className="list-row-main" onClick={onSelect} aria-pressed={selected}>
      {content}
    </button>
  ) : (
    <div className="list-row-main">{content}</div>
  );
  return (
    <li className={cx("list-row", (to || onSelect) && "is-interactive", selected && "is-selected", tone && `list-row-${tone}`, dim && "is-dim", className)}>
      {main}
      {actions && <div className="list-row-actions">{actions}</div>}
    </li>
  );
}

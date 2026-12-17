/**
 * UI primitives. Hand-written, token-driven, keyboard accessible.
 * Screens compose these; they do not style raw elements themselves.
 */
import { AlertTriangle, Copy, LoaderCircle, type LucideIcon } from "lucide-react";
import type { ButtonHTMLAttributes, ReactNode } from "react";
import { useId } from "react";
import { AppError } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { errorReference, errorReport, failureCopy } from "@/lib/failures";

export function cx(...parts: (string | false | null | undefined)[]): string {
  return parts.filter(Boolean).join(" ");
}

type ButtonVariant = "primary" | "secondary" | "ghost" | "danger" | "danger-quiet";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: "md" | "sm";
  icon?: LucideIcon;
  /** Shows a spinner and blocks clicks while an action is in flight. */
  busy?: boolean;
}

export function Button({ variant = "secondary", size = "md", icon: Icon, busy = false, className, children, disabled, type = "button", ...rest }: ButtonProps) {
  return (
    <button type={type} className={cx("btn", `btn-${variant}`, size === "sm" && "btn-sm", className)} disabled={disabled || busy} aria-busy={busy || undefined} {...rest}>
      {busy ? <LoaderCircle className="spin" size={14} aria-hidden /> : Icon ? <Icon size={14} aria-hidden /> : null}
      {children != null && <span>{children}</span>}
    </button>
  );
}

interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  icon: LucideIcon;
  /** Accessible name, also the tooltip. */
  label: string;
  size?: number;
  active?: boolean;
}

export function IconButton({ icon: Icon, label, size = 15, active, className, type = "button", ...rest }: IconButtonProps) {
  return (
    <button type={type} className={cx("icon-btn", active && "is-active", className)} aria-label={label} title={label} {...rest}>
      <Icon size={size} aria-hidden />
    </button>
  );
}

export type Tone = "neutral" | "ok" | "warn" | "danger" | "accent";

export function Badge({ tone = "neutral", children, title }: { tone?: Tone; children: ReactNode; title?: string }) {
  return (
    <span className={cx("badge", `badge-${tone}`)} title={title}>
      {children}
    </span>
  );
}

/** A coloured status dot with its label. Status is never conveyed by colour alone. */
export function Status({ tone, children }: { tone: Tone; children: ReactNode }) {
  return (
    <span className={cx("status", `status-${tone}`)}>
      <span className="status-dot" aria-hidden />
      {children}
    </span>
  );
}

export function Kbd({ children }: { children: string }) {
  return (
    <span className="kbd-group">
      {children.split("+").map((key) => (
        <kbd key={key} className="kbd">
          {key}
        </kbd>
      ))}
    </span>
  );
}

export function Spinner({ label = "Loading" }: { label?: string }) {
  return (
    <span className="spinner" role="status">
      <LoaderCircle className="spin" size={14} aria-hidden />
      <span>{label}</span>
    </span>
  );
}

export function Skeleton({ lines = 3 }: { lines?: number }) {
  return (
    <div className="skeleton" role="status" aria-label="Loading">
      {Array.from({ length: lines }, (_, i) => (
        <div key={i} className="skeleton-line" style={{ width: `${88 - ((i * 17) % 40)}%` }} />
      ))}
    </div>
  );
}

interface SwitchProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  disabled?: boolean;
  /** Hide the visible label (it remains the accessible name). */
  compact?: boolean;
}

export function Switch({ checked, onChange, label, disabled, compact }: SwitchProps) {
  return (
    <button type="button" role="switch" aria-checked={checked} aria-label={compact ? label : undefined} title={compact ? label : undefined} className="switch" disabled={disabled} onClick={() => onChange(!checked)}>
      <span className="switch-track" aria-hidden>
        <span className="switch-thumb" />
      </span>
      {!compact && <span>{label}</span>}
    </button>
  );
}

interface FieldProps {
  label: string;
  hint?: ReactNode;
  error?: string | null;
  optional?: boolean;
  children: (props: { id: string; "aria-describedby": string | undefined; "aria-invalid": boolean | undefined }) => ReactNode;
}

/** Label, control, hint and error wired together for assistive technology. */
export function Field({ label, hint, error, optional, children }: FieldProps) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const describedBy = [hint ? hintId : null, error ? errorId : null].filter(Boolean).join(" ") || undefined;
  return (
    <div className="field">
      <label className="field-label" htmlFor={id}>
        {label}
        {optional && <span className="field-optional">optional</span>}
      </label>
      {children({ id, "aria-describedby": describedBy, "aria-invalid": error ? true : undefined })}
      {hint && (
        <p className="field-hint" id={hintId}>
          {hint}
        </p>
      )}
      {error && (
        <p className="field-error" id={errorId} role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

interface SegmentedProps<T extends string> {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
}

export function Segmented<T extends string>({ label, value, options, onChange }: SegmentedProps<T>) {
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map((o) => (
        <button key={o.value} type="button" role="radio" aria-checked={o.value === value} className={cx("segmented-item", o.value === value && "is-selected")} onClick={() => onChange(o.value)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

interface EmptyStateProps {
  icon?: LucideIcon;
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
  compact?: boolean;
}

export function EmptyState({ icon: Icon, title, children, actions, compact }: EmptyStateProps) {
  return (
    <div className={cx("empty", compact && "empty-compact")}>
      {Icon && <Icon size={compact ? 18 : 22} aria-hidden className="empty-icon" />}
      <h3 className="empty-title">{title}</h3>
      {children && <div className="empty-body">{children}</div>}
      {actions && <div className="empty-actions">{actions}</div>}
    </div>
  );
}

/** A failed load or action, explained. Classified provider failures get their specific wording. */
export function ErrorState({ error, title, onRetry, compact }: { error: unknown; title?: string; onRetry?: () => void; compact?: boolean }) {
  const app = error instanceof AppError ? error : null;
  const copy = app?.providerKind ? failureCopy(app.providerKind) : null;
  const message = error instanceof Error ? error.message : String(error);
  return (
    <div className={cx("error-state", compact && "error-state-compact")} role="alert">
      <AlertTriangle size={16} aria-hidden />
      <div className="error-state-body">
        <strong>{copy?.title ?? title ?? "Something went wrong"}</strong>
        <p className="selectable">{message}</p>
        {copy && <p className="muted">{copy.advice}</p>}
        <ErrorReference reference={errorReference(app?.code, app?.providerKind)} message={message} />
      </div>
      {onRetry && (
        <Button size="sm" onClick={onRetry}>
          Try again
        </Button>
      )}
    </div>
  );
}

/** The error's stable reference, with its details one click from the clipboard. */
export function ErrorReference({ reference, message }: { reference: string; message: string }) {
  return (
    <button type="button" className="error-ref" title="Copy the reference, time and message" onClick={() => void copyText(errorReport(reference, message), "Error details copied")}>
      <span className="mono">{reference}</span>
      <Copy size={11} aria-hidden />
      <span>Copy details</span>
    </button>
  );
}

export function Panel({ title, actions, children, flush, className }: { title?: ReactNode; actions?: ReactNode; children: ReactNode; flush?: boolean; className?: string }) {
  return (
    <section className={cx("panel", className)}>
      {(title || actions) && (
        <header className="panel-head">
          {title && <h2>{title}</h2>}
          {actions && <div className="panel-actions">{actions}</div>}
        </header>
      )}
      <div className={cx("panel-body", flush && "panel-body-flush")}>{children}</div>
    </section>
  );
}

/** Standard page frame: title row, optional description and actions, then content. */
export function Page({ title, description, actions, children, wide }: { title: string; description?: ReactNode; actions?: ReactNode; children: ReactNode; wide?: boolean }) {
  return (
    <div className="page-scroll">
      <div className={cx("page", wide && "page-wide")}>
        <header className="page-head">
          <div className="page-head-text">
            <h1>{title}</h1>
            {description && <p className="page-desc">{description}</p>}
          </div>
          {actions && <div className="page-actions">{actions}</div>}
        </header>
        {children}
      </div>
    </div>
  );
}

/** One figure in a metric strip. `value` is real data or an explicit unknown marker. */
export function Metric({ label, value, note, tone }: { label: string; value: ReactNode; note?: ReactNode; tone?: Tone }) {
  return (
    <div className="metric">
      <div className="metric-label">{label}</div>
      <div className={cx("metric-value num", tone && `tone-${tone}`)}>{value}</div>
      {note && <div className="metric-note">{note}</div>}
    </div>
  );
}

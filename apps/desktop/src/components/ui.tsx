/**
 * UI primitives. Hand-written, token-driven, keyboard accessible.
 * Screens compose these; they do not style raw elements themselves.
 */
import { AlertTriangle, ArrowUpRight, Copy, LoaderCircle, type LucideIcon } from "lucide-react";
import type { ButtonHTMLAttributes, MouseEvent, ReactNode } from "react";
import { useEffect, useId, useState } from "react";
import { Link } from "react-router";
import { AppError } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { errorReference, errorReport, failureCopy } from "@/lib/failures";
import { useRoving } from "@/lib/roving";
import { t } from "@/lib/i18n";
import { errorText } from "@/lib/i18n/errors";
import { backendText } from "@/lib/backendText";
import { refusedBy } from "@/lib/refusals";
import { BackendReason, RawDetail } from "./BackendReason";
import { RefusalStep } from "./Refusal";
import { Tooltip } from "./Tooltip";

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
  /**
   * Switches the button off and says why, in the owner's language; false or empty leaves it on.
   * Such a button keeps the keyboard focus and shows the reason on hover and focus, and screen
   * readers read it, where `disabled` alone would be silent.
   */
  why?: string | false | null;
}

export function Button({ variant = "secondary", size = "md", icon: Icon, busy = false, className, children, disabled, type = "button", why, ...rest }: ButtonProps) {
  const button = (off?: OffProps) => (
    <button type={type} className={cx("btn", `btn-${variant}`, size === "sm" && "btn-sm", className)} disabled={disabled || busy} aria-busy={busy || undefined} {...rest} {...off}>
      {busy ? <LoaderCircle className="spin" size={14} aria-hidden /> : Icon ? <Icon size={14} aria-hidden /> : null}
      {children != null && <span>{children}</span>}
    </button>
  );
  return why === undefined ? button() : <SwitchedOff why={busy || disabled ? null : why}>{button}</SwitchedOff>;
}

interface OffProps {
  "aria-disabled": true;
  "aria-describedby": string;
  onClick: (e: MouseEvent) => void;
}

/** Gives a button what `why` promises. The wrapper stays when the reason goes, so focus is not lost. */
function SwitchedOff({ why, children }: { why: string | false | null; children: (off?: OffProps) => ReactNode }) {
  const id = useId();
  return (
    <Tooltip content={why || ""}>
      {/* Also stops a form's Enter key, which presses its submit button. */}
      {children(why ? { "aria-disabled": true, "aria-describedby": id, onClick: (e) => e.preventDefault() } : undefined)}
      {why && (
        <span id={id} className="sr-only">
          {why}
        </span>
      )}
    </Tooltip>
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

/**
 * A status mark with its label. Status is never conveyed by colour alone: each tone
 * has its own shape (circle, square, diamond, ring), which also survives forced colours.
 */
export function Status({ tone, children, title }: { tone: Tone; children: ReactNode; title?: string }) {
  return (
    <span className={cx("status", `status-${tone}`)} title={title}>
      <span className="status-dot" aria-hidden />
      {children}
    </span>
  );
}

/**
 * A status mark without visible text (lists where the label would crowd the row).
 * The label is still read by screen readers, so the mark is never colour only.
 */
export function StatusDot({ tone, label, className }: { tone: Tone; label: string; className?: string }) {
  return (
    <span className={cx("status", `status-${tone}`, "status-mark", className)}>
      <span className="status-dot" aria-hidden />
      <span className="sr-only">{label}</span>
    </span>
  );
}

/** Splits "Ctrl+K" into its keys; a "+" that is itself the key ("+", "Ctrl++") stays a key. */
export function comboKeys(combo: string): string[] {
  return combo.split(/\+(?=.)/);
}

export function Kbd({ children }: { children: string }) {
  return (
    <span className="kbd-group">
      {comboKeys(children).map((key) => (
        <kbd key={key} className="kbd">
          {key}
        </kbd>
      ))}
    </span>
  );
}

export function Spinner({ label = t("ui.loading") }: { label?: string }) {
  return (
    <span className="spinner" role="status">
      <LoaderCircle className="spin" size={14} aria-hidden />
      <span>{label}</span>
    </span>
  );
}

export function Skeleton({ lines = 3 }: { lines?: number }) {
  return (
    <div className="skeleton" role="status" aria-label={t("ui.loading")}>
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
  /** Read out but not shown, where a heading right above already says the same. */
  labelHidden?: boolean;
  children: (props: { id: string; "aria-describedby": string | undefined; "aria-invalid": boolean | undefined }) => ReactNode;
}

/** Label, control, hint and error wired together for assistive technology. */
export function Field({ label, hint, error, optional, labelHidden, children }: FieldProps) {
  const id = useId();
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  const describedBy = [hint ? hintId : null, error ? errorId : null].filter(Boolean).join(" ") || undefined;
  return (
    <div className="field">
      <label className={labelHidden ? "sr-only" : "field-label"} htmlFor={id}>
        {label}
        {optional && <span className="field-optional">{t("ui.optional")}</span>}
      </label>
      {children({ id, "aria-describedby": describedBy, "aria-invalid": error ? true : undefined })}
      {hint && (
        <p className="field-hint" id={hintId}>
          {hint}
        </p>
      )}
      {/* Always rendered: a polite live region must exist before its text, and is not re-announced as an alert on every keystroke. */}
      <p className="field-error" id={errorId} aria-live="polite">
        {error ?? ""}
      </p>
    </div>
  );
}

interface SegmentedProps<T extends string> {
  label: string;
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
}

/** A radio group: one Tab stop, arrow keys move and select, Home and End go to the ends. */
export function Segmented<T extends string>({ label, value, options, onChange }: SegmentedProps<T>) {
  const item = useRoving({
    count: options.length,
    selectedIndex: options.findIndex((o) => o.value === value),
    onMove: (i) => {
      const option = options[i];
      if (option) onChange(option.value);
    },
    orientation: "horizontal",
  });
  return (
    <div className="segmented" role="radiogroup" aria-label={label}>
      {options.map((o, i) => (
        <button key={o.value} type="button" role="radio" aria-checked={o.value === value} className={cx("segmented-item", o.value === value && "is-selected")} onClick={() => onChange(o.value)} {...item(i)}>
          {o.label}
        </button>
      ))}
    </div>
  );
}

interface ApplySelectProps {
  /** The saved value. */
  value: string;
  /** Commits the chosen value; called only on the Apply button or Enter, never while browsing. */
  onApply: (value: string) => void;
  label: string;
  applyLabel?: string;
  disabled?: boolean;
  busy?: boolean;
  className?: string;
  children: ReactNode;
}

/**
 * A select whose change takes effect only on an explicit action (WCAG 3.2.2). Arrow keys on
 * a closed select fire a change for every step, so committing on change would perform each
 * intermediate choice.
 */
export function ApplySelect({ value, onApply, label, applyLabel = t("ui.apply"), disabled, busy, className, children }: ApplySelectProps) {
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  const dirty = draft !== value;
  const apply = () => {
    if (!dirty) return;
    onApply(draft);
    setDraft(value);
  };
  return (
    <span className="apply-select">
      <select
        className={className}
        aria-label={label}
        value={draft}
        disabled={disabled}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter" && dirty) {
            e.preventDefault();
            apply();
          } else if (e.key === "Escape" && dirty) {
            e.preventDefault();
            e.stopPropagation();
            setDraft(value);
          }
        }}
      >
        {children}
      </select>
      {dirty && (
        <>
          <Button size="sm" variant="primary" onClick={apply} busy={busy} disabled={disabled}>
            {applyLabel}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setDraft(value)}>
            Cancel
          </Button>
        </>
      )}
    </span>
  );
}

interface EmptyStateProps {
  icon?: LucideIcon;
  title: string;
  children?: ReactNode;
  actions?: ReactNode;
  compact?: boolean;
  /** Teaches the key that does the first step here, e.g. `{ keys: "C", label: "to create a task" }`. */
  shortcut?: { keys: string; label: string };
  /** In-app route that explains this area further. */
  learnHref?: string;
  /** Text of the learn link; defaults to "Learn more". */
  learnLabel?: string;
}

export function EmptyState({ icon: Icon, title, children, actions, compact, shortcut, learnHref, learnLabel }: EmptyStateProps) {
  return (
    <div className={cx("empty", compact && "empty-compact")}>
      {Icon && <Icon size={compact ? 18 : 22} aria-hidden className="empty-icon" />}
      <h3 className="empty-title">{title}</h3>
      {children && <div className="empty-body">{children}</div>}
      {shortcut && <KeyHint keys={shortcut.keys} label={shortcut.label} className="empty-shortcut" />}
      {(actions || learnHref) && (
        <div className="empty-actions">
          {actions}
          {learnHref && (
            <Link to={learnHref} className="link-btn empty-learn">
              {learnLabel ?? t("ui.learnMore")}
            </Link>
          )}
        </div>
      )}
    </div>
  );
}

/** A key combination with what it does: "[Ctrl] [K] to search". Kbd alone is for the keys only. */
export function KeyHint({ keys, label, className }: { keys: string; label: string; className?: string }) {
  return (
    <span className={cx("key-hint", className)}>
      <Kbd>{keys}</Kbd>
      <span>{label}</span>
    </span>
  );
}

/** A failed load or action, explained. Classified provider failures get their specific wording. */
export function ErrorState({ error, title, onRetry, compact }: { error: unknown; title?: string; onRetry?: () => void; compact?: boolean }) {
  const app = error instanceof AppError ? error : null;
  const copy = app?.providerKind ? failureCopy(app.providerKind, app.message) : null;
  const message = error instanceof Error ? error.message : String(error);
  const refused = refusedBy(error);
  const known = !refused && backendText(message).key !== null;
  const plain = errorText(error, t);
  return (
    <div className={cx("error-state", compact && "error-state-compact")} role="alert">
      <AlertTriangle size={16} aria-hidden />
      <div className="error-state-body">
        <strong>{copy?.title ?? title ?? t("ui.somethingWrong")}</strong>
        <p className="selectable">
          {/* A provider's own words say more than our summary of the kind, which stands beside them. */}
          {copy || known ? <BackendReason text={message} /> : plain}
          {!copy && !known && plain !== message && !message.endsWith(plain) && <RawDetail detail={refused?.detail ?? message} />}
        </p>
        {copy && <p className="muted">{copy.advice}</p>}
        {!refused && <ErrorReference reference={errorReference(app?.code, app?.providerKind)} message={message} />}
      </div>
      <RefusalStep error={error} />
      {onRetry && (
        <Button size="sm" onClick={onRetry}>
          {t("ui.tryAgain")}
        </Button>
      )}
    </div>
  );
}

/** The error's stable reference, with its details one click from the clipboard. */
export function ErrorReference({ reference, message }: { reference: string; message: string }) {
  return (
    <button type="button" className="error-ref" title={t("ui.copyDetailsTitle")} onClick={() => void copyText(errorReport(reference, message), t("ui.errorCopied"))}>
      <span className="mono">{reference}</span>
      <Copy size={11} aria-hidden />
      <span>{t("ui.copyDetails")}</span>
    </button>
  );
}

/**
 * How a panel sits on the page:
 * - `card` (default): bordered surface, for a thing you can pick up or act on as a unit;
 * - `plain`: no border or fill, only the heading; for ordinary page sections;
 * - `inset`: sunken, for code, output and other read-only material.
 */
export type PanelVariant = "card" | "plain" | "inset";

export function Panel({ title, actions, children, flush, className, variant = "card" }: { title?: ReactNode; actions?: ReactNode; children: ReactNode; flush?: boolean; className?: string; variant?: PanelVariant }) {
  return (
    <section className={cx("panel", variant !== "card" && `panel-${variant}`, className)}>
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
            <h1 tabIndex={-1}>{title}</h1>
            {description && <p className="page-desc">{description}</p>}
          </div>
          {actions && <div className="page-actions">{actions}</div>}
        </header>
        {children}
      </div>
    </div>
  );
}

/**
 * A page section: a heading row (with an optional count and actions) above its content, with no
 * box around it. Use it instead of a bordered Panel for the ordinary parts of a page.
 */
export function Section({ title, count, description, actions, children, className, headingLevel = 2 }: { title: ReactNode; count?: number; description?: ReactNode; actions?: ReactNode; children: ReactNode; className?: string; headingLevel?: 2 | 3 }) {
  const Heading = headingLevel === 2 ? "h2" : "h3";
  return (
    <section className={cx("section", className)}>
      <header className="section-head">
        <Heading className="section-title">
          {title}
          {count !== undefined && <span className="section-count num">{count}</span>}
        </Heading>
        {actions && <div className="section-actions">{actions}</div>}
      </header>
      {description && <p className="section-desc">{description}</p>}
      {children}
    </section>
  );
}

/**
 * One figure that opens the list it summarises. `value: null` means the figure is not recorded
 * and is shown as such; never pass a made-up number to fill the tile.
 */
export function StatTile({ label, value, note, tone, to, icon: Icon }: { label: string; value: ReactNode | null; note?: ReactNode; tone?: Tone; to?: string; icon?: LucideIcon }) {
  const body = (
    <>
      <span className="stat-label">
        {Icon && <Icon size={14} aria-hidden />}
        {label}
        {to && <ArrowUpRight size={12} aria-hidden className="stat-go" />}
      </span>
      {value === null ? <span className="stat-value stat-unknown">{t("ui.notRecorded")}</span> : <span className={cx("stat-value num", tone && `tone-${tone}`)}>{value}</span>}
      {note && <span className="stat-note">{note}</span>}
    </>
  );
  return to ? (
    <Link to={to} className="stat-tile is-link">
      {body}
    </Link>
  ) : (
    <div className="stat-tile">{body}</div>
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

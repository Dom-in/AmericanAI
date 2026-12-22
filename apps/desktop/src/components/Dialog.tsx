import { X } from "lucide-react";
import { useId, useLayoutEffect, useRef, type ReactNode, type SyntheticEvent } from "react";
import { captureFocus } from "@/lib/focusReturn";
import { Announcer } from "./Announcer";
import { Button, IconButton, cx } from "./ui";
import { t } from "@/lib/i18n";

interface DialogProps {
  open: boolean;
  onClose: () => void;
  title: string;
  description?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
  size?: "sm" | "md" | "lg";
}

/** Where focus starts in a dialog: an element marked data-autofocus, else the first field. */
export const DIALOG_INITIAL_FOCUS = "[data-autofocus], .dialog-body :is(input, select, textarea):not([disabled]):not([type=hidden])";

/**
 * Escape. React also hands a dialog the `cancel` of a dialog opened inside it, and of a file picker:
 * those must not close this one and lose what was filled in.
 */
export function cancelDialog(e: Pick<SyntheticEvent, "target" | "currentTarget" | "preventDefault">, onClose: () => void): void {
  if (e.target !== e.currentTarget) return;
  e.preventDefault();
  onClose();
}

/**
 * Modal dialog on the native <dialog> element: the browser provides the focus
 * trap, Escape handling and inertness of the page behind. Focus return is ours:
 * callers unmount the dialog when it closes, before the browser could restore it,
 * so the opener is captured on open and refocused on close or unmount.
 */
export function Dialog({ open, onClose, title, description, children, footer, size = "md" }: DialogProps) {
  const ref = useRef<HTMLDialogElement>(null);
  const titleId = useId();
  const descId = useId();

  useLayoutEffect(() => {
    const el = ref.current;
    if (!open || !el) return;
    const restoreFocus = captureFocus();
    if (!el.open) el.showModal();
    el.querySelector<HTMLElement>(DIALOG_INITIAL_FOCUS)?.focus();
    return () => {
      if (el.open) el.close();
      restoreFocus();
    };
  }, [open]);

  // A dialog with steps swaps its content: the button that was pressed is gone and focus with it.
  // Bring it back inside, so the keyboard and a screen reader go on from the new step.
  useLayoutEffect(() => {
    const el = ref.current;
    if (!open || !el?.open || el.contains(document.activeElement)) return;
    (el.querySelector<HTMLElement>(DIALOG_INITIAL_FOCUS) ?? el.querySelector<HTMLElement>(".dialog-foot button:not([disabled])"))?.focus();
  }, [open, title]);

  if (!open) return null;
  return (
    <dialog
      ref={ref}
      className={cx("dialog", `dialog-${size}`)}
      aria-labelledby={titleId}
      aria-describedby={description ? descId : undefined}
      onCancel={(e) => cancelDialog(e, onClose)}
      onClose={(e) => {
        // A second Escape in a row closes a native dialog even when `cancel` was refused (while it
        // is busy, for example). It is still open for its owner, so put it back; otherwise it is
        // lost, and the button that opens it does nothing.
        const el = e.currentTarget;
        if (e.target === el && el.isConnected && !el.open) el.showModal();
      }}
      onMouseDown={(e) => {
        // A press on the backdrop (the dialog element itself) dismisses.
        if (e.target === ref.current) onClose();
      }}
    >
      <div className="dialog-surface">
        <header className="dialog-head">
          <div>
            <h2 className="dialog-title" id={titleId}>
              {title}
            </h2>
            {description && (
              <p className="dialog-desc" id={descId}>
                {description}
              </p>
            )}
          </div>
          <IconButton icon={X} label={t("common.close")} onClick={onClose} />
        </header>
        <div className="dialog-body">{children}</div>
        {footer && <footer className="dialog-foot">{footer}</footer>}
      </div>
      <Announcer />
    </dialog>
  );
}

interface ConfirmProps {
  open: boolean;
  onClose: () => void;
  onConfirm: () => void;
  title: string;
  children: ReactNode;
  confirmLabel: string;
  danger?: boolean;
  busy?: boolean;
}

export function ConfirmDialog({ open, onClose, onConfirm, title, children, confirmLabel, danger, busy }: ConfirmProps) {
  return (
    <Dialog
      open={open}
      onClose={onClose}
      title={title}
      size="sm"
      footer={
        <>
          <Button variant="ghost" onClick={onClose} data-autofocus>
            {t("common.cancel")}
          </Button>
          <Button variant={danger ? "danger" : "primary"} onClick={onConfirm} busy={busy}>
            {confirmLabel}
          </Button>
        </>
      }
    >
      <div className="confirm-body">{children}</div>
    </Dialog>
  );
}

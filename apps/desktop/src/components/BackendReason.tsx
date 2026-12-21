/** A reason or error line the backend wrote, in the chosen language, with its English one click away. */
import { useState } from "react";
import { backendText, type Waits } from "@/lib/backendText";
import { useT } from "@/lib/i18n";

/**
 * Shows `text` translated when the app knows the sentence. The app's own English detail (which
 * accounts and models were tried, for example) stays behind a "Details" button.
 */
export function BackendReason({ text, className, waits }: { text: string | null | undefined; className?: string; waits?: Waits }) {
  const t = useT();
  const shown = backendText(text, waits);
  if (!shown.text) return null;
  return (
    <span className={className}>
      {shown.text}
      {shown.detail && <DetailToggle detail={shown.detail} label={t("records.details")} />}
    </span>
  );
}

/** Raw English the owner may want to read or copy, hidden until asked for. */
export function RawDetail({ detail, className }: { detail: string | null | undefined; className?: string }) {
  const t = useT();
  if (!detail) return null;
  return (
    <span className={className}>
      <DetailToggle detail={detail} label={t("records.details")} />
    </span>
  );
}

function DetailToggle({ detail, label }: { detail: string; label: string }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      {" "}
      <button type="button" className="link-btn" aria-expanded={open} onClick={() => setOpen((o) => !o)}>
        {label}
      </button>
      {open && <span className="muted selectable"> {detail}</span>}
    </>
  );
}

import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

/** A small quiet action on a card (copy, show all, expand). */
export function CardButton({ icon: Icon, onClick, expanded, children }: { icon?: LucideIcon; onClick: () => void; expanded?: boolean; children: ReactNode }) {
  return (
    <button type="button" className="rr-card-btn" onClick={onClick} aria-expanded={expanded}>
      {Icon && <Icon size={13} aria-hidden />}
      {children}
    </button>
  );
}

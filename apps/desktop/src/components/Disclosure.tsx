/**
 * Rare controls and background facts behind one quiet line. A native <details>, so the keyboard,
 * find in page and screen readers work as usual. Anything the owner must see before deciding
 * (a price, a warning, an approval) stays outside it.
 */
import type { ReactNode } from "react";
import "./disclosure.css";

export function Disclosure({ label, children }: { label: string; children: ReactNode }) {
  return (
    <details className="disclosure">
      <summary>{label}</summary>
      <div className="disclosure-body">{children}</div>
    </details>
  );
}

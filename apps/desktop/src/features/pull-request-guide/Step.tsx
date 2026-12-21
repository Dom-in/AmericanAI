/** The frame of an open step: why it is not done, then what does it. */
import type { ReactNode } from "react";
import { Link } from "react-router";

export function Step({ why, children }: { why: string; children?: ReactNode }) {
  return (
    <div className="guide-body">
      <p>{why}</p>
      {children}
    </div>
  );
}

/** A button that leads to the screen where it is done. */
export function GoTo({ to, primary = true, onGo, children }: { to: string; primary?: boolean; onGo?: (() => void) | undefined; children: string }) {
  return (
    <div className="guide-actions">
      <Link to={to} onClick={onGo} className={primary ? "btn btn-primary" : "btn btn-secondary"}>
        <span>{children}</span>
      </Link>
    </div>
  );
}

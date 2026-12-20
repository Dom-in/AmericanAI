/** The start of every "use your own account" card, always the same: its title, one line, the button. */
import type { ReactNode } from "react";

export function SignInOffer({ title, line, children }: { title: string; line: string; children: ReactNode }) {
  return (
    <div className="vendor-signin-offer">
      <div className="vendor-signin-words">
        <strong>{title}</strong>
        <p>{line}</p>
      </div>
      {children}
    </div>
  );
}

import type { LucideIcon } from "lucide-react";
import type { ReactNode } from "react";

/** One way to connect: what it is, what it costs, one button. */
export function Way({ icon: Icon, title, children, action }: { icon: LucideIcon; title: string; children: ReactNode; action: ReactNode }) {
  return (
    <li className="connect-way">
      <span className="connect-way-icon" aria-hidden>
        <Icon size={18} />
      </span>
      <div className="connect-way-text">
        <h3>{title}</h3>
        <p>{children}</p>
      </div>
      {action}
    </li>
  );
}

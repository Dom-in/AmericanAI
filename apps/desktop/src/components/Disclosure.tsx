/**
 * A part of a screen most people rarely need: a title and one line saying what it is for, closed
 * until asked for. The content mounts on first open, so a closed section loads nothing, and stays
 * mounted afterwards, so half-typed text survives closing it. Never put approvals, a Stop control
 * or a warning inside: those stay in view.
 */
import { ChevronRight } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import "./disclosure.css";

export function Disclosure({ title, summary, children, defaultOpen = false }: { title: string; summary?: ReactNode; children: ReactNode; defaultOpen?: boolean }) {
  const id = useId();
  const [open, setOpen] = useState(defaultOpen);
  const [opened, setOpened] = useState(defaultOpen);
  const toggle = () => {
    setOpened(true);
    setOpen((o) => !o);
  };
  return (
    <section className="disclosure">
      <h2 className="disclosure-head">
        <button type="button" className="disclosure-toggle" aria-expanded={open} aria-controls={id} aria-describedby={summary ? `${id}-summary` : undefined} onClick={toggle}>
          <ChevronRight size={16} aria-hidden className="disclosure-mark" />
          <span>{title}</span>
        </button>
      </h2>
      {summary && (
        <p className="disclosure-summary" id={`${id}-summary`}>
          {summary}
        </p>
      )}
      <div id={id} className="disclosure-body" hidden={!open}>
        {opened && children}
      </div>
    </section>
  );
}

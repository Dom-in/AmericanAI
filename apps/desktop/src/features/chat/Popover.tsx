import type { LucideIcon } from "lucide-react";
import { useEffect, useRef, useState, type ReactNode } from "react";
import { IconButton } from "@/components/ui";

/** An icon button with a small panel under it. Esc or a click elsewhere closes it and focus returns to the button. */
export function Popover({ label, icon, active, children }: { label: string; icon: LucideIcon; active?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const button = () => root.current?.querySelector<HTMLElement>("button");

  useEffect(() => {
    if (!open) return;
    root.current?.querySelector<HTMLElement>(".chat-pop :is(input:checked, input, button, a)")?.focus();
    const outside = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", outside);
    return () => window.removeEventListener("pointerdown", outside);
  }, [open]);

  return (
    <div
      className="chat-pop-root"
      ref={root}
      onKeyDown={(e) => {
        if (e.key !== "Escape" || !open) return;
        e.preventDefault();
        e.stopPropagation();
        setOpen(false);
        button()?.focus();
      }}
      onBlur={(e) => {
        if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget as Node)) setOpen(false);
      }}
    >
      <IconButton icon={icon} label={label} active={active || open} aria-expanded={open} onClick={() => setOpen((o) => !o)} />
      {open && (
        <div className="chat-pop" role="group" aria-label={label}>
          {children}
        </div>
      )}
    </div>
  );
}

/**
 * A part of a page that a link can lead to by `#id`: it opens the closed sections around and in
 * it, scrolls there and takes the focus. The router does not follow a hash by itself.
 */
import { useEffect, useRef, type ReactNode } from "react";
import { useLocation } from "react-router";
import { focusProgrammatically } from "@/lib/focusReturn";
import "./refusal.css";

/** After the page heading took the focus (app/routeFocus.ts), and what was opened is drawn. */
const AFTER_HEADING_MS = 150;

export function Spot({ id, children }: { id: string; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const { hash, key } = useLocation();
  useEffect(() => {
    if (hash !== `#${id}`) return;
    const timer = setTimeout(() => {
      const el = ref.current;
      if (!el) return;
      for (let d = el.closest("details"); d; d = d.parentElement?.closest("details") ?? null) d.open = true;
      el.querySelector<HTMLButtonElement>('.disclosure-toggle[aria-expanded="false"]')?.click();
      el.scrollIntoView({ block: "start" });
      focusProgrammatically(el);
    }, AFTER_HEADING_MS);
    return () => clearTimeout(timer);
  }, [hash, key, id]);
  return (
    <div id={id} ref={ref} className="spot">
      {children}
    </div>
  );
}

import { useEffect, useState, type ReactNode } from "react";
import { cx } from "@/components/ui";
import { focusProgrammatically } from "@/lib/focusReturn";
import { t } from "@/lib/i18n";

export interface SettingsSection {
  id: string;
  label: string;
}

/** One settings section, a target for the index. */
export function Section({ id, children }: { id: string; children: ReactNode }) {
  return (
    <div id={id} className="settings-section" data-settings-section>
      {children}
    </div>
  );
}

/**
 * The list of sections beside a long settings page. Choosing one scrolls to it and moves focus
 * to its heading; the section in view is marked as current.
 */
export function SettingsIndex({ sections }: { sections: readonly SettingsSection[] }) {
  const [current, setCurrent] = useState<string | null>(sections[0]?.id ?? null);

  // The current section is the last one whose top has passed the top of the page's scroll area.
  useEffect(() => {
    const first = sections[0] ? document.getElementById(sections[0].id) : null;
    const scroller = first?.closest<HTMLElement>(".page-scroll");
    if (!scroller) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const top = scroller.getBoundingClientRect().top + 48;
      let at = sections[0]?.id ?? null;
      for (const s of sections) {
        const el = document.getElementById(s.id);
        if (el && el.getBoundingClientRect().top <= top) at = s.id;
      }
      // At the very bottom the last sections can never reach the top: the last one wins.
      if (scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 2) at = sections[sections.length - 1]?.id ?? at;
      setCurrent(at);
    };
    const onScroll = () => {
      if (!frame) frame = requestAnimationFrame(update);
    };
    scroller.addEventListener("scroll", onScroll, { passive: true });
    update();
    return () => {
      scroller.removeEventListener("scroll", onScroll);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [sections]);

  const go = (id: string) => {
    const section = document.getElementById(id);
    if (!section) return;
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    section.scrollIntoView({ block: "start", behavior: reduce ? "auto" : "smooth" });
    const heading = section.querySelector<HTMLElement>("h2, h3");
    if (heading) focusProgrammatically(heading);
    setCurrent(id);
  };

  return (
    <nav className="settings-index" aria-label={t("settings.sectionsLabel")}>
      <ul>
        {sections.map((s) => (
          <li key={s.id}>
            <button type="button" className={cx("settings-index-item", current === s.id && "is-current")} aria-current={current === s.id ? "location" : undefined} onClick={() => go(s.id)}>
              {s.label}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}

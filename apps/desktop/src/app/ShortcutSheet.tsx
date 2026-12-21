/**
 * The keyboard shortcut sheet (Ctrl+/, ? or Settings): every global shortcut, go-to chord and
 * screen shortcut, generated from the lists in shortcuts.ts so it cannot drift from what is
 * registered (tests read the handlers). Filterable.
 */
import { Search } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/Dialog";
import { Kbd } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { useSendKey } from "./appearance";
import { CHORDS, PLACE_SHORTCUTS, SEND_CTRL_ENTER_HELP, SHORTCUT_HELP, SHORTCUT_PLACES, type ShortcutPlace } from "./shortcuts";

interface Row {
  keys: readonly string[];
  /** "chord": press one key, then the next (G then H). "set": keys shown side by side (J K). */
  kind: "single" | "chord" | "set";
  description: string;
}

export interface SheetSection {
  title: string;
  rows: Row[];
}

/**
 * The sheet's sections for a send key, filtered by `query`: everywhere, go-to chords, then one
 * section per screen that has its own keys. Pure, unit tested.
 */
export function shortcutSections(sendKey: "enter" | "ctrl-enter", query: string, labels: { general: string; goTo: string }): SheetSection[] {
  const general: Row[] = SHORTCUT_HELP.map((s) => (s.combo === "Enter" && sendKey === "ctrl-enter" ? SEND_CTRL_ENTER_HELP : s)).map((s) => ({ keys: [s.combo], kind: "single", description: s.description }));
  const goTo: Row[] = CHORDS.map((c) => ({ keys: ["G", c.key.toUpperCase()], kind: "chord", description: c.description }));
  const places = (Object.keys(SHORTCUT_PLACES) as ShortcutPlace[]).map((place) => ({
    title: SHORTCUT_PLACES[place],
    rows: PLACE_SHORTCUTS.filter((s) => s.place === place).map((s): Row => ({ keys: s.keys, kind: s.keys.length > 1 ? "set" : "single", description: s.description })),
  }));
  const q = query.trim().toLowerCase();
  const match = (title: string) => (r: Row) => q === "" || r.description.toLowerCase().includes(q) || r.keys.join(" ").toLowerCase().includes(q) || title.toLowerCase().includes(q);
  return [{ title: labels.general, rows: general }, { title: labels.goTo, rows: goTo }, ...places].map((s) => ({ title: s.title, rows: s.rows.filter(match(s.title)) })).filter((s) => s.rows.length > 0);
}

export function ShortcutSheet({ open, onClose }: { open: boolean; onClose: () => void }) {
  const t = useT();
  const sendKey = useSendKey();
  const [query, setQuery] = useState("");
  const sections = shortcutSections(sendKey, query, { general: t("app.shortcutsGeneral"), goTo: t("app.shortcutsGoTo") });
  const close = () => {
    setQuery("");
    onClose();
  };

  return (
    <Dialog open={open} onClose={close} title={t("app.shortcutsTitle")} description={t("app.shortcutsLead")}>
      <div className="shortcut-sheet">
        <label className="search">
          <Search size={14} aria-hidden />
          <input className="input" type="search" value={query} onChange={(e) => setQuery(e.target.value)} placeholder={t("app.shortcutsFilter")} aria-label={t("app.shortcutsFilter")} autoFocus />
        </label>
        {sections.length === 0 && <p className="muted">{t("app.shortcutsNone", { query })}</p>}
        {sections.map((section) => (
          <section key={section.title} aria-label={section.title}>
            <h3 className="shortcut-sheet-head">{section.title}</h3>
            <dl className="shortcut-list">
              {section.rows.map((r) => (
                <div key={r.keys.join(" ")} className="shortcut-row">
                  <dt>
                    {r.kind === "chord" ? (
                      <span className="shortcut-chord" aria-label={t("app.chordKeys", { first: r.keys[0]!, second: r.keys[1]! })}>
                        <Kbd>{r.keys[0]!}</Kbd>
                        <span aria-hidden>{t("app.then")}</span>
                        <Kbd>{r.keys[1]!}</Kbd>
                      </span>
                    ) : (
                      <span className="shortcut-chord">
                        {r.keys.map((k) => (
                          <Kbd key={k}>{k}</Kbd>
                        ))}
                      </span>
                    )}
                  </dt>
                  <dd>{r.description}</dd>
                </div>
              ))}
            </dl>
          </section>
        ))}
      </div>
    </Dialog>
  );
}

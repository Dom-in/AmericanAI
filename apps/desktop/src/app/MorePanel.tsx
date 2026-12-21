/** Everything that is not on the simple rail, by group, with the switch that puts it all there. */
import { useEffect, useRef, type FocusEvent, type RefObject } from "react";
import { Switch } from "@/components/ui";
import { t, useT } from "@/lib/i18n";
import { AreaRow } from "./AreaRow";
import { moreGroups, type NavArea, type NavBadge, type NavNeeds } from "./nav";

interface Props {
  /** The More button: focus returns to it, and a press on it is not "outside". */
  anchor: RefObject<HTMLButtonElement | null>;
  badges: ReadonlyMap<string, NavBadge>;
  /** What the person has: areas that need more are left out. */
  has: NavNeeds;
  current: NavArea | undefined;
  pinned: readonly string[];
  onTogglePin: (id: string) => void;
  showAll: boolean;
  onShowAllChange: (showAll: boolean) => void;
  onClose: () => void;
}

export function MorePanel({ anchor, badges, has, current, pinned, onTogglePin, showAll, onShowAllChange, onClose }: Props) {
  useT();
  const ref = useRef<HTMLElement>(null);
  const close = useRef(onClose);
  close.current = onClose;

  useEffect(() => {
    ref.current?.querySelector<HTMLElement>("a")?.focus();
    const outside = (target: EventTarget | null) => target instanceof Node && !ref.current?.contains(target) && !anchor.current?.contains(target);
    const onPointer = (e: PointerEvent) => {
      if (outside(e.target)) close.current();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      close.current();
      anchor.current?.focus();
    };
    document.addEventListener("pointerdown", onPointer, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      document.removeEventListener("pointerdown", onPointer, true);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [anchor]);

  // Tabbing past the last control leaves the panel, so it closes.
  const onBlur = (e: FocusEvent<HTMLElement>) => {
    const next = e.relatedTarget;
    if (next instanceof Node && !e.currentTarget.contains(next) && !anchor.current?.contains(next)) onClose();
  };

  return (
    <nav ref={ref} className="more-panel" id="more-panel" aria-label={t("app.moreTitle")} onBlur={onBlur}>
      <div className="more-groups">
        {moreGroups(has, current).map(({ hub, areas }) => (
          <section key={hub.id} className="more-group" aria-labelledby={`more-${hub.id}`}>
            <h2 className="more-head" id={`more-${hub.id}`}>
              {hub.label}
            </h2>
            <ul className="context-list">
              {areas.map((area) => (
                <AreaRow key={area.id} area={area} badge={badges.get(area.id)} pinned={pinned.includes(area.id)} onTogglePin={() => onTogglePin(area.id)} />
              ))}
            </ul>
          </section>
        ))}
      </div>
      <div className="more-foot">
        <Switch checked={showAll} onChange={onShowAllChange} label={t("app.showAllFeatures")} />
        <span className="faint">{t("app.showAllFeaturesHint")}</span>
      </div>
    </nav>
  );
}

/**
 * Two-level navigation: a rail of hubs, and beside it the list of what the
 * current hub contains. Both are derived from the registry in `nav.ts`.
 */
import { PanelLeft, PanelLeftClose, Pin, PinOff } from "lucide-react";
import { useEffect } from "react";
import { NavLink, useLocation } from "react-router";
import { cx } from "@/components/ui";
import { HUBS, areaForPath, areasOfHub, hubById, hubIsPlanned, hubLanding, pinnedAreas, togglePinned, type Hub, type HubId, type NavArea } from "./nav";
import { t, useT } from "@/lib/i18n";

interface Props {
  collapsed: boolean;
  onToggle: () => void;
  pinned: readonly string[];
  onPinnedChange: (pinned: string[]) => void;
}

/** The area last opened in each hub, for this session: the rail returns you to where you were. */
const lastVisited = new Map<HubId, string>();

export function Sidebar({ collapsed, onToggle, pinned, onPinnedChange }: Props) {
  useT();
  const { pathname } = useLocation();
  const current = areaForPath(pathname);
  const currentHub = current?.hub ?? "home";
  useEffect(() => {
    if (current) lastVisited.set(current.hub, current.id);
  }, [current]);

  const listed = areasOfHub(currentHub);
  // A hub with a single area needs no second level.
  const hasList = listed.length > 1;
  const pins = pinnedAreas(pinned);
  const mainHubs = HUBS.filter((h) => h.id !== "system");

  return (
    <>
      <nav className="rail" aria-label={t("app.navMain")}>
        <ul className="rail-list">
          {mainHubs.map((hub) => (
            <RailHub key={hub.id} hub={hub} active={hub.id === currentHub} />
          ))}
        </ul>
        {pins.length > 0 && (
          <ul className="rail-list rail-pins" aria-label={t("app.pinned")}>
            {pins.map((area) => (
              <li key={area.id}>
                <NavLink to={area.path} end={area.path === "/"} className={cx("rail-btn", current?.id === area.id && "is-current-pin")} aria-current={current?.id === area.id ? "page" : undefined} aria-label={t("app.pinnedArea", { label: area.label })} title={t("app.pinnedArea", { label: area.label })}>
                  <area.icon size={16} aria-hidden />
                </NavLink>
              </li>
            ))}
          </ul>
        )}
        <ul className="rail-list rail-foot">
          <li>
            <button type="button" className="rail-btn" onClick={onToggle} disabled={!hasList} aria-expanded={hasList ? !collapsed : undefined} aria-controls={hasList && !collapsed ? "context-nav" : undefined} aria-keyshortcuts="Control+B" aria-label={t("app.sectionList")} title={`${collapsed ? t("app.showSectionList") : t("app.hideSectionList")} (Ctrl+B)`}>
              {collapsed ? <PanelLeft size={18} aria-hidden /> : <PanelLeftClose size={18} aria-hidden />}
            </button>
          </li>
          <RailHub hub={hubById("system")} active={currentHub === "system"} />
        </ul>
      </nav>
      {hasList && !collapsed && (
        <nav className="context" id="context-nav" aria-label={hubById(currentHub).label}>
          <div className="context-head">{hubById(currentHub).label}</div>
          <ul className="context-list">
            {listed.map((area) => (
              <ContextItem key={area.id} area={area} pinned={pinned.includes(area.id)} onTogglePin={() => onPinnedChange(togglePinned(pinned, area.id))} />
            ))}
          </ul>
        </nav>
      )}
    </>
  );
}

function RailHub({ hub, active }: { hub: Hub; active: boolean }) {
  const planned = hubIsPlanned(hub.id);
  const target = hubLanding(hub.id, lastVisited.get(hub.id));
  const label = planned ? t("app.plannedHub", { label: hub.label }) : hub.label;
  return (
    <li>
      <NavLink to={target.path} end={target.path === "/"} className={cx("rail-btn", active && "is-active", planned && "is-planned")} aria-label={label} aria-current={active ? "page" : undefined} title={label}>
        <hub.icon size={18} aria-hidden />
        {planned && <span className="rail-planned" aria-hidden />}
      </NavLink>
    </li>
  );
}

function ContextItem({ area, pinned, onTogglePin }: { area: NavArea; pinned: boolean; onTogglePin: () => void }) {
  const Icon = area.icon;
  const planned = area.status === "planned";
  return (
    <li className="nav-row">
      <NavLink to={area.path} end={area.path === "/"} className={({ isActive }) => cx("nav-item", isActive && "is-active", planned && "is-planned")}>
        <Icon size={16} aria-hidden />
        <span className="nav-label">{area.label}</span>
        {planned && (
          <span className="nav-planned" title={t("app.plannedNotInBuild")}>
            <span className="sr-only">{t("app.planned")}</span>
          </span>
        )}
      </NavLink>
      <button type="button" className={cx("nav-pin", pinned && "is-pinned")} onClick={onTogglePin} aria-label={pinned ? t("app.unpinArea", { label: area.label }) : t("app.pinArea", { label: area.label })} aria-pressed={pinned} title={pinned ? t("app.unpinFromRail") : t("app.pinToRail")}>
        {pinned ? <PinOff size={13} aria-hidden /> : <Pin size={13} aria-hidden />}
      </button>
    </li>
  );
}

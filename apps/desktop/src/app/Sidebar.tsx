/**
 * The sidebar: one labelled list of hubs, with the areas of each hub beneath it.
 * The current hub is open; others open on request and stay as the user left them.
 * Ctrl+B collapses it to icons only, each with a tooltip. Everything is derived
 * from the registry in `nav.ts`.
 */
import { ChevronRight, PanelLeft, PanelLeftClose, Pin, PinOff } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, NavLink, useLocation } from "react-router";
import { Tooltip } from "@/components/Tooltip";
import { cx } from "@/components/ui";
import { useWorkCounts } from "@/lib/queries";
import { t, useT } from "@/lib/i18n";
import {
  HUBS,
  areaForPath,
  areasOfHub,
  hubById,
  hubIsOpen,
  hubIsPlanned,
  hubLanding,
  hubWaiting,
  navBadges,
  pinnedAreas,
  togglePinned,
  type Hub,
  type HubId,
  type NavArea,
  type NavBadge,
} from "./nav";

interface Props {
  collapsed: boolean;
  onToggle: () => void;
  pinned: readonly string[];
  onPinnedChange: (pinned: string[]) => void;
}

/** The area last opened in each hub, for this session: a hub returns you to where you were. */
const lastVisited = new Map<HubId, string>();

const OPEN_KEY = "aai.nav.open";
const FOOT_HUBS: readonly HubId[] = ["later", "system"];

function readOpen(): Record<string, boolean> {
  try {
    const raw = localStorage.getItem(OPEN_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : {};
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) return {};
    return Object.fromEntries(Object.entries(parsed).filter((e): e is [string, boolean] => typeof e[1] === "boolean"));
  } catch {
    // Unreadable or blocked storage: start with only the current hub open.
    return {};
  }
}

function saveOpen(open: Record<string, boolean>) {
  try {
    localStorage.setItem(OPEN_KEY, JSON.stringify(open));
  } catch {
    // Storage full or blocked: the sections still work, they are just not remembered.
  }
}

function countLabel(b: NavBadge): string {
  return b.kind === "waiting" ? t("app.navWaiting", { count: b.count }) : t("app.navWorking", { count: b.count });
}

export function Sidebar({ collapsed, onToggle, pinned, onPinnedChange }: Props) {
  useT();
  const { pathname } = useLocation();
  const current = areaForPath(pathname);
  const currentHub = current?.hub ?? "home";
  const badges = navBadges(useWorkCounts().data);
  const [open, setOpen] = useState(readOpen);
  useEffect(() => {
    if (current) lastVisited.set(current.hub, current.id);
  }, [current]);

  const toggleHub = (id: HubId) =>
    setOpen((prev) => {
      const next = { ...prev, [id]: !hubIsOpen(id, currentHub, prev) };
      saveOpen(next);
      return next;
    });

  const pins = pinnedAreas(pinned);
  const togglePin = (id: string) => onPinnedChange(togglePinned(pinned, id));
  const hubProps = (hub: Hub): HubItemProps => ({
    hub,
    currentHub,
    currentArea: current?.id,
    collapsed,
    isOpen: hubIsOpen(hub.id, currentHub, open),
    onToggleOpen: () => toggleHub(hub.id),
    badges,
    pinned,
    onTogglePin: togglePin,
  });
  const toggleLabel = collapsed ? t("app.expandSidebar") : t("app.collapseSidebar");

  return (
    <nav className={cx("sidebar", collapsed && "is-collapsed")} id="sidebar" aria-label={t("app.navMain")}>
      <div className="sidebar-scroll">
        {pins.length > 0 && (
          <div className="side-group">
            {!collapsed && (
              <h2 className="side-heading" id="side-pinned">
                {t("app.pinned")}
              </h2>
            )}
            <ul className="side-list" aria-labelledby={collapsed ? undefined : "side-pinned"} aria-label={collapsed ? t("app.pinned") : undefined}>
              {pins.map((area) => {
                const badge = badges.get(area.id);
                if (!collapsed) return <AreaItem key={area.id} area={area} withIcon badge={badge} pinned onTogglePin={() => togglePin(area.id)} />;
                const label = t("app.pinnedArea", { label: area.label });
                return (
                  <li key={area.id}>
                    <IconLink to={area.path} icon={area.icon} label={badge ? `${label}, ${countLabel(badge)}` : label} tip={label} current={current?.id === area.id} dot={badge?.kind === "waiting"} />
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        <ul className="side-list side-hubs">
          {HUBS.filter((h) => !FOOT_HUBS.includes(h.id)).map((hub) => (
            <HubItem key={hub.id} {...hubProps(hub)} />
          ))}
        </ul>
      </div>
      <ul className="side-list side-foot">
        {FOOT_HUBS.map((id) => (
          <HubItem key={id} {...hubProps(hubById(id))} />
        ))}
        <li>
          <Tooltip content={toggleLabel} shortcut="Ctrl+B" side="right">
            <button type="button" className={cx(collapsed ? "side-icon" : "side-hub", "side-toggle")} onClick={onToggle} aria-expanded={!collapsed} aria-controls="sidebar" aria-keyshortcuts="Control+B" aria-label={toggleLabel}>
              {collapsed ? <PanelLeft size={18} aria-hidden /> : <PanelLeftClose size={18} aria-hidden />}
              {!collapsed && <span className="nav-label">{toggleLabel}</span>}
            </button>
          </Tooltip>
        </li>
      </ul>
    </nav>
  );
}

interface HubItemProps {
  hub: Hub;
  currentHub: HubId;
  currentArea: string | undefined;
  collapsed: boolean;
  isOpen: boolean;
  onToggleOpen: () => void;
  badges: ReadonlyMap<string, NavBadge>;
  pinned: readonly string[];
  onTogglePin: (id: string) => void;
}

function HubItem({ hub, currentHub, currentArea, collapsed, isOpen, onToggleOpen, badges, pinned, onTogglePin }: HubItemProps) {
  const areas = areasOfHub(hub.id);
  const active = hub.id === currentHub;
  const planned = hubIsPlanned(hub.id);
  const target = hubLanding(hub.id, lastVisited.get(hub.id));
  const waiting = hubWaiting(hub.id, badges);
  const label = planned ? t("app.plannedHub", { label: hub.label }) : hub.label;

  if (collapsed) {
    const named = waiting > 0 ? `${label}, ${t("app.navWaiting", { count: waiting })}` : label;
    return (
      <li>
        <IconLink to={target.path} icon={hub.icon} label={named} tip={label} current={active} planned={planned} dot={waiting > 0} />
      </li>
    );
  }

  const listId = `side-areas-${hub.id}`;
  const expandable = areas.length > 1;
  const showOpen = expandable && isOpen;
  const Icon = hub.icon;
  const inner = (
    <>
      <Icon size={18} aria-hidden />
      <span className="nav-label">{hub.label}</span>
      {waiting > 0 && !showOpen && <Count count={waiting} kind="waiting" />}
    </>
  );

  return (
    <li className={cx("side-hub-row", showOpen && "is-open")}>
      <div className="side-hub-line">
        {/* A hub with nothing built only opens its list; one with screens goes to its landing area. */}
        {planned && expandable ? (
          <button type="button" className={cx("side-hub", "is-planned", active && "is-active")} onClick={onToggleOpen} aria-expanded={showOpen} aria-controls={showOpen ? listId : undefined}>
            {inner}
            <ChevronRight className="side-chevron" size={14} aria-hidden />
          </button>
        ) : (
          <Link to={target.path} className={cx("side-hub", active && "is-active", planned && "is-planned")} aria-current={active && !showOpen ? "true" : undefined}>
            {inner}
          </Link>
        )}
        {expandable && !planned && (
          <button type="button" className="side-disclose" onClick={onToggleOpen} aria-expanded={showOpen} aria-controls={showOpen ? listId : undefined} aria-label={showOpen ? t("app.hideAreas", { label: hub.label }) : t("app.showAreas", { label: hub.label })}>
            <ChevronRight className="side-chevron" size={14} aria-hidden />
          </button>
        )}
      </div>
      {showOpen && (
        <ul className="side-list side-areas" id={listId} aria-label={hub.label}>
          {areas.map((area) => (
            <AreaItem key={area.id} area={area} badge={badges.get(area.id)} pinned={pinned.includes(area.id)} onTogglePin={() => onTogglePin(area.id)} current={area.id === currentArea} />
          ))}
        </ul>
      )}
    </li>
  );
}

function AreaItem({ area, badge, pinned, onTogglePin, withIcon, current }: { area: NavArea; badge?: NavBadge; pinned: boolean; onTogglePin: () => void; withIcon?: boolean; current?: boolean }) {
  const Icon = area.icon;
  const planned = area.status === "planned";
  return (
    <li className="nav-row">
      <NavLink to={area.path} end={area.path === "/"} className={({ isActive }) => cx("nav-item", (isActive || current) && "is-active", planned && "is-planned")}>
        {withIcon && <Icon size={16} aria-hidden />}
        <span className="nav-label">{area.label}</span>
        {badge && <Count {...badge} />}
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

function Count(badge: NavBadge) {
  return (
    <span className={cx("nav-count", badge.kind === "waiting" && "is-waiting")}>
      <span aria-hidden>{badge.count}</span>
      <span className="sr-only">{countLabel(badge)}</span>
    </span>
  );
}

interface IconLinkProps {
  to: string;
  icon: NavArea["icon"];
  /** The accessible name, including any count. */
  label: string;
  tip: string;
  current: boolean;
  planned?: boolean;
  dot?: boolean;
}

function IconLink({ to, icon: Icon, label, tip, current, planned, dot }: IconLinkProps) {
  return (
    <Tooltip content={tip} side="right">
      <Link to={to} className={cx("side-icon", current && "is-active", planned && "is-planned")} aria-current={current ? "true" : undefined} aria-label={label}>
        <Icon size={18} aria-hidden />
        {dot && <span className="side-dot" aria-hidden />}
        {planned && <span className="rail-planned" aria-hidden />}
      </Link>
    </Tooltip>
  );
}

/**
 * The rail: a narrow column of icons, each with a tooltip. A new user sees five (Chat, Tasks,
 * Marketplace, Activity, Settings) and "More", which holds everything else. With "Show all
 * features" every group is on the rail and its screens are listed beside it.
 * What appears where is decided by `railFor` in `nav.ts`.
 */
import { Ellipsis, PanelLeft, PanelLeftClose, Search } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Link, useLocation } from "react-router";
import { Tooltip } from "@/components/Tooltip";
import { cx } from "@/components/ui";
import { t, useT } from "@/lib/i18n";
import { useWorkCounts } from "@/lib/queries";
import { useChatList } from "@/features/chat/data";
import { unreadChats } from "@/features/chat/people";
import { AreaRow, badgeLabel } from "./AreaRow";
import { MorePanel } from "./MorePanel";
import { areaForPath, areasOfHub, hubById, listedAreas, navBadges, railFor, togglePinned, type HubId, type RailItem } from "./nav";
import { useNavNeeds } from "./navNeeds";

interface Props {
  collapsed: boolean;
  onToggle: () => void;
  showAll: boolean;
  onShowAllChange: (showAll: boolean) => void;
  pinned: readonly string[];
  onPinnedChange: (pinned: string[]) => void;
  /** Opens quick search (also Ctrl+K). */
  onOpenSearch?: () => void;
}

/** The area last opened in each hub, for this session: the rail returns you to where you were. */
const lastVisited = new Map<HubId, string>();

export function Sidebar({ collapsed, onToggle, showAll, onShowAllChange, pinned, onPinnedChange, onOpenSearch }: Props) {
  useT();
  const { pathname } = useLocation();
  const current = areaForPath(pathname);
  const badges = navBadges(useWorkCounts().data, unreadChats(useChatList().data));
  const has = useNavNeeds();
  const [moreOpen, setMoreOpen] = useState(false);
  const moreRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (current) lastVisited.set(current.hub, current.id);
  }, [current]);
  // Arriving somewhere closes the panel.
  useEffect(() => setMoreOpen(false), [pathname]);

  const rail = railFor({ showAll, current, pinned, badges, lastVisited });
  const togglePin = (id: string) => onPinnedChange(togglePinned(pinned, id));
  // The chat has its own column of people, and a group of one needs no list.
  const listed = showAll && current && current.hub !== "chat" ? listedAreas(areasOfHub(current.hub), has, current) : [];
  const hasList = listed.length > 1;
  const toggleLabel = collapsed ? t("app.showSectionList") : t("app.hideSectionList");

  return (
    <>
      <nav className="rail" aria-label={t("app.navMain")}>
        {onOpenSearch && (
          <div className="rail-search">
            <Tooltip content={t("quickSearch.title")} shortcut="Ctrl+K" side="right">
              <button type="button" className="rail-btn" onClick={onOpenSearch} aria-keyshortcuts="Control+K" aria-label={t("quickSearch.title")}>
                <Search size={20} aria-hidden />
              </button>
            </Tooltip>
          </div>
        )}
        <ul className="rail-list">
          {rail.main.map((item) => (
            <RailLink key={item.key} item={item} />
          ))}
        </ul>
        {rail.extra.length > 0 && (
          <ul className="rail-list rail-extra">
            {rail.extra.map((item) => (
              <RailLink key={item.key} item={item} />
            ))}
          </ul>
        )}
        <div className="rail-more">
          <Tooltip content={t("app.more")} side="right">
            <button ref={moreRef} type="button" className={cx("rail-btn", moreOpen && "is-open")} onClick={() => setMoreOpen((o) => !o)} aria-expanded={moreOpen} aria-controls={moreOpen ? "more-panel" : undefined} aria-label={t("app.more")}>
              <Ellipsis size={20} aria-hidden />
            </button>
          </Tooltip>
        </div>
        <ul className="rail-list rail-foot">
          {hasList && (
            <li>
              <Tooltip content={toggleLabel} shortcut="Ctrl+B" side="right">
                <button type="button" className="rail-btn" onClick={onToggle} aria-expanded={!collapsed} aria-controls={collapsed ? undefined : "context-nav"} aria-keyshortcuts="Control+B" aria-label={toggleLabel}>
                  {collapsed ? <PanelLeft size={20} aria-hidden /> : <PanelLeftClose size={20} aria-hidden />}
                </button>
              </Tooltip>
            </li>
          )}
          {rail.foot.map((item) => (
            <RailLink key={item.key} item={item} />
          ))}
        </ul>
      </nav>
      {moreOpen && <MorePanel anchor={moreRef} badges={badges} has={has} current={current} pinned={pinned} onTogglePin={togglePin} showAll={showAll} onShowAllChange={onShowAllChange} onClose={() => setMoreOpen(false)} />}
      {hasList && !collapsed && current && (
        <nav className="context" id="context-nav" aria-label={hubById(current.hub).label}>
          <div className="context-head">{hubById(current.hub).label}</div>
          <ul className="context-list">
            {listed.map((area) => (
              <AreaRow key={area.id} area={area} badge={badges.get(area.id)} pinned={pinned.includes(area.id)} onTogglePin={() => togglePin(area.id)} />
            ))}
          </ul>
        </nav>
      )}
    </>
  );
}

function RailLink({ item }: { item: RailItem }) {
  const name = item.badge ? `${item.label}, ${badgeLabel(item.badge)}` : item.label;
  return (
    <li>
      <Tooltip content={item.label} side="right">
        <Link to={item.to} className={cx("rail-btn", item.active && "is-active")} aria-label={name} aria-current={item.active ? "page" : undefined}>
          <item.icon size={20} aria-hidden />
          {item.badge && (
            <span className={cx("count-badge rail-count", item.badge.kind === "working" && "is-working")} aria-hidden>
              {item.badge.count > 99 ? "99+" : item.badge.count}
            </span>
          )}
        </Link>
      </Tooltip>
    </li>
  );
}

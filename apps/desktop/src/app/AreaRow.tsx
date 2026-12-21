import { Pin, PinOff } from "lucide-react";
import { NavLink } from "react-router";
import { cx } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { NavArea, NavBadge } from "./nav";

export function badgeLabel(b: NavBadge): string {
  return t(b.kind === "waiting" ? "app.navWaiting" : b.kind === "unread" ? "app.navUnread" : "app.navWorking", { count: b.count });
}

/** One screen in a list: icon, name, live count, and a pin that appears on hover and focus. */
export function AreaRow({ area, badge, pinned, onTogglePin }: { area: NavArea; badge?: NavBadge; pinned: boolean; onTogglePin: () => void }) {
  const planned = area.status === "planned";
  return (
    <li className="nav-row">
      <NavLink to={area.path} end className={({ isActive }) => cx("nav-item", isActive && "is-active", planned && "is-planned")}>
        <area.icon size={17} aria-hidden />
        <span className="nav-label">{area.label}</span>
        {badge && (
          <span className={cx("count-badge", badge.kind === "working" && "count-badge-quiet")}>
            <span aria-hidden>{badge.count}</span>
            <span className="sr-only">{badgeLabel(badge)}</span>
          </span>
        )}
        {planned && <span className="sr-only">{t("app.planned")}</span>}
      </NavLink>
      {!planned && (
        <button type="button" className={cx("nav-pin", pinned && "is-pinned")} onClick={onTogglePin} aria-label={pinned ? t("app.unpinArea", { label: area.label }) : t("app.pinArea", { label: area.label })} aria-pressed={pinned} title={pinned ? t("app.unpinFromRail") : t("app.pinToRail")}>
          {pinned ? <PinOff size={14} aria-hidden /> : <Pin size={14} aria-hidden />}
        </button>
      )}
    </li>
  );
}

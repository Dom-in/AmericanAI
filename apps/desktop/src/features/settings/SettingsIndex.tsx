import { Bell, Info, Palette, ShieldCheck, type LucideIcon } from "lucide-react";
import type { ReactNode } from "react";
import { useLocation, useSearchParams } from "react-router";
import { cx } from "@/components/ui";
import { t } from "@/lib/i18n";
import { groupFrom, groupOf, groupsWith, type SettingsGroup } from "./groups";

export interface SettingsSection {
  id: string;
  label: string;
}

const ICON: Record<SettingsGroup, LucideIcon> = { look: Palette, alerts: Bell, safety: ShieldCheck, app: Info };

function useGroup(): [SettingsGroup, (group: SettingsGroup) => void] {
  const [params, setParams] = useSearchParams();
  const state = useLocation().state as { focus?: unknown } | null;
  // The version in the status bar opens Settings at Updates (features/updates FOCUS_UPDATES).
  const group = params.get("tab") === null && state?.focus === "updates" ? groupOf("settings-sec-updates") : groupFrom(params.get("tab"));
  return [group, (tab) => setParams({ tab }, { replace: true })];
}

/** One settings section. Only the sections of the chosen group are on the page. */
export function Section({ id, children }: { id: string; children: ReactNode }) {
  const [group] = useGroup();
  if (groupOf(id) !== group) return null;
  return (
    <div id={id} className="settings-section">
      {children}
    </div>
  );
}

/** The groups of settings. Each says what it holds, so the owner finds a setting without opening every group. */
export function SettingsIndex({ sections }: { sections: readonly SettingsSection[] }) {
  const [current, choose] = useGroup();
  return (
    <nav className="settings-index" aria-label={t("settings.sectionsLabel")}>
      <ul>
        {groupsWith(sections.map((s) => s.id)).map((g) => {
          const Icon = ICON[g];
          return (
            <li key={g}>
              <button type="button" className={cx("settings-index-item", current === g && "is-current")} aria-current={current === g ? "true" : undefined} onClick={() => choose(g)}>
                <Icon size={16} aria-hidden />
                <span className="settings-index-text">
                  <span>{t(`settingsGroups.${g}`)}</span>
                  <small>
                    {sections
                      .filter((s) => groupOf(s.id) === g)
                      .map((s) => s.label)
                      .join(", ")}
                  </small>
                </span>
              </button>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}

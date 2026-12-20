import { Copy } from "lucide-react";
import { NAV_AREAS, pinnedAreas, togglePinned } from "@/app/nav";
import { SHORTCUT_HELP } from "@/app/shortcuts";
import { ErrorState, IconButton, Kbd, Page, Panel, Segmented, Skeleton, Status, Switch, cx } from "@/components/ui";
import { ACCENTS, hasBackend, type Accent, type Theme } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { toast } from "@/lib/toast";
import { formatBytes, humanize } from "@/lib/format";
import { useEmergencyStop, usePreferenceState, useSystemInfo } from "@/lib/queries";
import { useRoving } from "@/lib/roving";
import { UI_SIZES, setDisplay, useDisplay, type UiSize } from "@/app/display";
import { ComfortSettings } from "@/app/ComfortSettings";
import { GettingStartedPanel } from "@/features/onboarding/GuideEntry";
import { UpdatesPanel } from "@/features/updates/UpdatesPanel";
import { DiscordPresenceSettings } from "@/features/discord-presence/DiscordPresenceSettings";
import { presenceApi } from "@/lib/api-presence";
import { AppLockPanel } from "./AppLockPanel";
import { NotificationsPanel } from "./NotificationsPanel";
import { PhoneLinkPanel } from "./PhoneLinkPanel";
import { t, LOCALES, setLocale, useLocale, localizeFields, type Locale } from "@/lib/i18n";

const THEMES: readonly { value: Theme; label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "Match Windows" },
];
for (const theme of THEMES) localizeFields(theme, `settings.theme.${theme.value}`, ["label"]);

const UI_SIZE_OPTIONS = UI_SIZES.map((s) => ({ value: String(s), label: `${s}%` }));

export function SettingsPage() {
  const locale = useLocale();
  const { preferences, update, loaded } = usePreferenceState();
  const system = useSystemInfo();
  const stop = useEmergencyStop();
  const pins = pinnedAreas(preferences.pinned);
  const display = useDisplay();
  const swatch = useRoving({ count: ACCENTS.length, selectedIndex: ACCENTS.indexOf(preferences.accent), onMove: (i) => update({ accent: ACCENTS[i] }) });

  return (
    <Page title={t("settings.title")} description={t("settings.description")}>
      <Panel title={t("settings.language")}>
        <dl className="dl settings-dl">
          <dt>
            <label htmlFor="settings-language">{t("settings.language")}</label>
          </dt>
          <dd>
            <select id="settings-language" className="select" value={locale} onChange={(e) => setLocale(e.target.value as Locale).catch((error: unknown) => toast("error", t("settings.languageFailed"), String(error)))}>
              {LOCALES.map((l) => (
                <option key={l.code} value={l.code} lang={l.code}>
                  {l.name}
                </option>
              ))}
            </select>
            <p className="field-hint">{t("settings.languageHint")}</p>
          </dd>
        </dl>
      </Panel>

      <Panel title={t("settings.appearance")}>
        {!loaded ? (
          <Skeleton lines={2} />
        ) : (
          <dl className="dl settings-dl">
            <dt>{t("settings.themeLabel")}</dt>
            <dd>
              <Segmented label={t("settings.themeLabel")} value={preferences.theme} options={THEMES} onChange={(theme) => update({ theme })} />
            </dd>
            <dt>{t("settings.accent")}</dt>
            <dd>
              <div className="swatches" role="radiogroup" aria-label={t("settings.accent")}>
                {ACCENTS.map((accent: Accent, i) => (
                  <button key={accent} {...swatch(i)} type="button" role="radio" aria-checked={preferences.accent === accent} className={cx("swatch", preferences.accent === accent && "is-selected")} data-accent={accent} onClick={() => update({ accent })} title={humanize(accent)}>
                    <span className="swatch-dot" aria-hidden />
                    {humanize(accent)}
                  </button>
                ))}
              </div>
              <p className="field-hint">{t("settings.accentHint")}</p>
            </dd>
            <dt>{t("settings.uiSize")}</dt>
            <dd>
              <Segmented label={t("settings.uiSize")} value={String(display.size)} options={UI_SIZE_OPTIONS} onChange={(v) => setDisplay({ size: Number(v) as UiSize })} />
              <p className="field-hint">{t("settings.uiSizeHint")}</p>
            </dd>
            <dt>{t("settings.motion")}</dt>
            <dd>
              <Switch checked={display.motion === "reduce"} onChange={(on) => setDisplay({ motion: on ? "reduce" : "system" })} label={t("settings.reduceMotion")} />
              <p className="field-hint">{t("settings.motionHint")}</p>
            </dd>
            <ComfortSettings />
            <dt>{t("settings.navigation")}</dt>
            <dd>
              <Switch checked={preferences.nav_collapsed} onChange={(nav_collapsed) => update({ nav_collapsed })} label={t("settings.hideSectionList")} />
            </dd>
          </dl>
        )}
      </Panel>

      <GettingStartedPanel />

      <AppLockPanel />
      {hasBackend() && <DiscordPresenceSettings api={presenceApi} />}
      <NotificationsPanel />
      {hasBackend() && <PhoneLinkPanel />}

      <Panel title={t("settings.pinnedAreas")}>
        <p className="muted settings-lead">{t("settings.pinnedLead")} {pins.length === 0 ? t("settings.nothingPinned") : t("settings.pinnedInOrder", { list: pins.map((a) => a.label).join(", ") })}</p>
        <div className="pin-grid">
          {NAV_AREAS.map((a) => (
            <button key={a.id} type="button" className="chip" aria-pressed={preferences.pinned.includes(a.id)} onClick={() => update({ pinned: togglePinned(preferences.pinned, a.id) })}>
              <a.icon size={12} aria-hidden />
              {a.label}
            </button>
          ))}
        </div>
      </Panel>

      <Panel title={t("settings.shortcuts")} flush>
        <table aria-label={t("settings.shortcuts")} className="table">
          <thead>
            <tr>
              <th scope="col">{t("settings.shortcut")}</th>
              <th scope="col">{t("settings.action")}</th>
            </tr>
          </thead>
          <tbody>
            {SHORTCUT_HELP.map((s) => (
              <tr key={s.combo}>
                <td style={{ width: 180 }}>
                  <Kbd>{s.combo}</Kbd>
                </td>
                <td>{s.description}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </Panel>

      <Panel title={t("settings.dataSafety")}>
        {system.error ? (
          <ErrorState compact error={system.error} onRetry={() => void system.refetch()} />
        ) : !system.data ? (
          <Skeleton />
        ) : (
          <dl className="dl settings-dl">
            <dt>{t("settings.dataFolder")}</dt>
            <dd>
              <PathValue path={system.data.data_dir} />
              <p className="field-hint">{t("settings.dataFolderHint")}</p>
            </dd>
            <dt>{t("settings.database")}</dt>
            <dd>
              <PathValue path={system.data.database_path} />
              <p className="field-hint num">{t("settings.databaseHint", { size: formatBytes(system.data.database_size_bytes) })}</p>
            </dd>
            <dt>{t("settings.logFiles")}</dt>
            <dd>
              <PathValue path={system.data.log_dir} />
              <p className="field-hint">{t("settings.logFilesHint")}</p>
            </dd>
            <dt>{t("settings.apiKeys")}</dt>
            <dd>
              {system.data.credential_store}
              <p className="field-hint">{t("settings.apiKeysHint")}</p>
            </dd>
            <dt>{t("settings.emergencyStop")}</dt>
            <dd>{stop.data ? <Status tone={stop.data.engaged ? "danger" : "ok"}>{stop.data.engaged ? t("settings.stopEngaged") : t("settings.stopReleased")}</Status> : "…"}
              <p className="field-hint">{t("settings.stopHint")}</p>
            </dd>
          </dl>
        )}
      </Panel>

      <UpdatesPanel />

      <Panel title={t("settings.about")}>
        {system.data ? (
          <dl className="dl settings-dl">
            <dt>AmericanAI</dt>
            <dd className="num">
              {t("settings.version", { version: system.data.app_version })}
              {system.data.debug_build ? ` ${t("settings.devBuild")}` : ""}
            </dd>
            <dt>{t("settings.runtime")}</dt>
            <dd className="num">
              Tauri {system.data.tauri_version} · {system.data.os} {system.data.arch}
            </dd>
            <dt>{t("settings.inThisBuild")}</dt>
            <dd>{NAV_AREAS.filter((a) => a.status === "live").map((a) => a.label).join(", ")}</dd>
            <dt>{t("settings.planned")}</dt>
            <dd className="muted">{NAV_AREAS.filter((a) => a.status === "planned").map((a) => a.label).join(", ")}</dd>
          </dl>
        ) : (
          <Skeleton lines={2} />
        )}
      </Panel>
    </Page>
  );
}

function PathValue({ path }: { path: string }) {
  return (
    <span className="path-value">
      <span className="mono selectable">{path}</span>
      <IconButton icon={Copy} label={t("settings.copyPath")} size={13} onClick={() => void copyText(path, t("settings.pathCopied"))} />
    </span>
  );
}

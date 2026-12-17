import { Copy } from "lucide-react";
import { NAV_AREAS, pinnedAreas, togglePinned } from "@/app/nav";
import { SHORTCUT_HELP } from "@/app/shortcuts";
import { ErrorState, IconButton, Kbd, Page, Panel, Segmented, Skeleton, Status, Switch, cx } from "@/components/ui";
import { ACCENTS, type Accent, type Theme } from "@/lib/api";
import { copyText } from "@/lib/clipboard";
import { formatBytes, humanize } from "@/lib/format";
import { useEmergencyStop, usePreferenceState, useSystemInfo } from "@/lib/queries";

const THEMES: readonly { value: Theme; label: string }[] = [
  { value: "dark", label: "Dark" },
  { value: "light", label: "Light" },
  { value: "system", label: "Match Windows" },
];

export function SettingsPage() {
  const { preferences, update, loaded } = usePreferenceState();
  const system = useSystemInfo();
  const stop = useEmergencyStop();
  const pins = pinnedAreas(preferences.pinned);

  return (
    <Page title="Settings" description="Appearance and navigation are saved with your data and apply immediately.">
      <Panel title="Appearance">
        {!loaded ? (
          <Skeleton lines={2} />
        ) : (
          <dl className="dl settings-dl">
            <dt>Theme</dt>
            <dd>
              <Segmented label="Theme" value={preferences.theme} options={THEMES} onChange={(theme) => update({ theme })} />
            </dd>
            <dt>Accent colour</dt>
            <dd>
              <div className="swatches" role="radiogroup" aria-label="Accent colour">
                {ACCENTS.map((accent: Accent) => (
                  <button key={accent} type="button" role="radio" aria-checked={preferences.accent === accent} className={cx("swatch", preferences.accent === accent && "is-selected")} data-accent={accent} onClick={() => update({ accent })} title={humanize(accent)}>
                    <span className="swatch-dot" aria-hidden />
                    {humanize(accent)}
                  </button>
                ))}
              </div>
              <p className="field-hint">Used for selection, focus and primary actions. Red stays reserved for errors and the emergency stop.</p>
            </dd>
            <dt>Navigation</dt>
            <dd>
              <Switch checked={preferences.nav_collapsed} onChange={(nav_collapsed) => update({ nav_collapsed })} label="Hide the section list beside the rail" />
            </dd>
          </dl>
        )}
      </Panel>

      <Panel title="Pinned areas">
        <p className="muted settings-lead">Pinned areas are listed first in the navigation. {pins.length === 0 ? "Nothing is pinned." : `Pinned, in order: ${pins.map((a) => a.label).join(", ")}.`}</p>
        <div className="pin-grid">
          {NAV_AREAS.map((a) => (
            <button key={a.id} type="button" className="chip" aria-pressed={preferences.pinned.includes(a.id)} onClick={() => update({ pinned: togglePinned(preferences.pinned, a.id) })}>
              <a.icon size={12} aria-hidden />
              {a.label}
            </button>
          ))}
        </div>
      </Panel>

      <Panel title="Keyboard shortcuts" flush>
        <table className="table">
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

      <Panel title="Data and safety">
        {system.error ? (
          <ErrorState compact error={system.error} onRetry={() => void system.refetch()} />
        ) : !system.data ? (
          <Skeleton />
        ) : (
          <dl className="dl settings-dl">
            <dt>Data folder</dt>
            <dd>
              <PathValue path={system.data.data_dir} />
              <p className="field-hint">Conversations, accounts, the model registry, usage and the event log live here, on this machine.</p>
            </dd>
            <dt>Database</dt>
            <dd>
              <PathValue path={system.data.database_path} />
              <p className="field-hint num">{formatBytes(system.data.database_size_bytes)} on disk, including its write-ahead log.</p>
            </dd>
            <dt>Log files</dt>
            <dd>
              <PathValue path={system.data.log_dir} />
              <p className="field-hint">One file per day; the last 14 are kept.</p>
            </dd>
            <dt>API keys</dt>
            <dd>
              {system.data.credential_store}
              <p className="field-hint">Keys are held by the operating system, not in the database. The app can use a stored key but never displays it.</p>
            </dd>
            <dt>Emergency stop</dt>
            <dd>{stop.data ? <Status tone={stop.data.engaged ? "danger" : "ok"}>{stop.data.engaged ? "Engaged: all model activity is halted" : "Released: model activity is allowed"}</Status> : "…"}
              <p className="field-hint">Controlled from the Stop button in the title bar. The state survives restarts.</p>
            </dd>
          </dl>
        )}
      </Panel>

      <Panel title="About">
        {system.data ? (
          <dl className="dl settings-dl">
            <dt>AmericanAI</dt>
            <dd className="num">
              Version {system.data.app_version}
              {system.data.debug_build ? " (development build)" : ""}
            </dd>
            <dt>Runtime</dt>
            <dd className="num">
              Tauri {system.data.tauri_version} · {system.data.os} {system.data.arch}
            </dd>
            <dt>In this build</dt>
            <dd>{NAV_AREAS.filter((a) => a.status === "live").map((a) => a.label).join(", ")}</dd>
            <dt>Planned</dt>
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
      <IconButton icon={Copy} label="Copy path" size={13} onClick={() => void copyText(path, "Path copied")} />
    </span>
  );
}

/**
 * Settings > Discord: whether AmericanAI shows a Rich Presence on the owner's
 * Discord profile, how much it says, and a live preview of the card friends
 * see. All data goes through the `api` prop (see README.md); nothing here
 * calls Tauri.
 */
import { Activity as ActivityIcon, Moon } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Monogram } from "@/components/Logo";
import { ErrorState, Panel, Segmented, Skeleton, Status, Switch } from "@/components/ui";
import { useT } from "@/lib/i18n";
import { DETAIL_OPTIONS, STATUS_POLL_MS, badgeKind, detailHint, formatElapsed, sharingSummary, statusLine, withChange } from "./logic";
import type { Activity, DiscordPresenceApi, PresenceSettings, PresenceStatus } from "./types";
import "./discord-presence.css";

/** Brand name, the same in every language. */
const BRAND = "Discord";

export interface DiscordPresenceSettingsProps {
  api: DiscordPresenceApi;
  /** Clock for the elapsed time in the preview (tests pass a fixed one). */
  now?: () => number;
  /** How often the connection status is re-read. */
  statusPollMs?: number;
}

/** The section, loading through the adapter. Shows a skeleton until settings arrive. */
export function DiscordPresenceSettings({ api, now = Date.now, statusPollMs = STATUS_POLL_MS }: DiscordPresenceSettingsProps) {
  const [settings, setSettings] = useState<PresenceSettings | null>(null);
  const [loadError, setLoadError] = useState<unknown>(null);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [status, setStatus] = useState<PresenceStatus | null>(null);
  const [preview, setPreview] = useState<Activity | null | undefined>(undefined);
  const [nowMs, setNowMs] = useState(now);
  const saved = useRef<PresenceSettings | null>(null);
  const saving = useRef(0);
  const t = useT();

  const load = useCallback(() => {
    setLoadError(null);
    api.getSettings().then(
      (s) => {
        saved.current = s;
        setSettings(s);
      },
      (e: unknown) => setLoadError(e),
    );
  }, [api]);

  useEffect(load, [load]);

  // Connection status: read now and every few seconds while the section is open.
  useEffect(() => {
    let live = true;
    const read = () =>
      api.status().then(
        (s) => live && setStatus(s),
        () => live && setStatus(null),
      );
    void read();
    const timer = setInterval(read, statusPollMs);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [api, statusPollMs]);

  // Preview: rebuilt by the backend for the settings on screen.
  useEffect(() => {
    if (!settings) return;
    let live = true;
    api.preview(settings).then(
      (a) => live && setPreview(a),
      () => live && setPreview(undefined),
    );
    return () => {
      live = false;
    };
  }, [api, settings]);

  // The elapsed clock ticks only while the preview shows one.
  const ticking = Boolean(preview?.timestamps);
  useEffect(() => {
    if (!ticking) return;
    const timer = setInterval(() => setNowMs(now()), 1000);
    return () => clearInterval(timer);
  }, [ticking, now]);

  const change = useCallback(
    (next: PresenceSettings) => {
      setSettings(next);
      setSaveError(null);
      const ticket = ++saving.current;
      api.saveSettings(next).then(
        () => {
          saved.current = next;
          void api.status().then(setStatus, () => setStatus(null));
        },
        (e: unknown) => {
          // Only the latest change reverts; an older failure is superseded.
          if (ticket !== saving.current) return;
          setSettings(saved.current);
          setSaveError(e instanceof Error ? e.message : String(e));
        },
      );
    },
    [api],
  );

  if (loadError) {
    return (
      <Panel title={BRAND}>
        <ErrorState compact error={loadError} title={t("discordPresence.loadError")} onRetry={load} />
      </Panel>
    );
  }
  if (!settings) {
    return (
      <Panel title={BRAND}>
        <Skeleton lines={3} />
      </Panel>
    );
  }
  return <DiscordPresenceView settings={settings} status={status} preview={preview} nowMs={nowMs} saveError={saveError} onChange={change} />;
}

export interface DiscordPresenceViewProps {
  settings: PresenceSettings;
  status: PresenceStatus | null;
  /** undefined = still loading or unavailable; null = nothing is shown. */
  preview: Activity | null | undefined;
  nowMs: number;
  saveError: string | null;
  onChange: (settings: PresenceSettings) => void;
}

/** The loaded section, without data fetching (rendered directly in tests). */
export function DiscordPresenceView({ settings, status, preview, nowMs, saveError, onChange }: DiscordPresenceViewProps) {
  const line = statusLine(settings.enabled, status);
  const summaryId = useId();
  const off = !settings.enabled;
  const t = useT();
  return (
    <Panel title={BRAND}>
      <div className="dp-layout">
        <dl className="dl settings-dl dp-controls">
          <dt>{t("discordPresence.richPresence")}</dt>
          <dd>
            <Switch checked={settings.enabled} onChange={(on) => onChange(withChange(settings, "enabled", on))} label={t("discordPresence.enableLabel")} />
            <p className="dp-status" role="status">
              <Status tone={line.tone}>{line.text}</Status>
            </p>
            <p className="field-hint" id={summaryId}>
              {t("discordPresence.summaryNote", { summary: sharingSummary(settings) })}
            </p>
          </dd>
          <dt>{t("discordPresence.detailTitle")}</dt>
          <dd>
            {off ? (
              <p className="field-hint">{t("discordPresence.turnOnHint")}</p>
            ) : (
              <>
                <Segmented label={t("discordPresence.detailLabel")} value={settings.detail} options={DETAIL_OPTIONS} onChange={(detail) => onChange(withChange(settings, "detail", detail))} />
                <p className="field-hint">{detailHint(settings.detail)}</p>
              </>
            )}
          </dd>
          <dt>{t("discordPresence.alsoShow")}</dt>
          <dd className="dp-switches">
            <Switch checked={settings.show_elapsed_time} disabled={off} onChange={(on) => onChange(withChange(settings, "show_elapsed_time", on))} label={t("discordPresence.elapsedLabel")} />
            <Switch checked={settings.show_button} disabled={off} onChange={(on) => onChange(withChange(settings, "show_button", on))} label={t("discordPresence.buttonLabel")} />
            <p className="field-hint">{t("discordPresence.buttonHint")}</p>
          </dd>
        </dl>
        <div className="dp-preview">
          <p className="dp-preview-label">{t("discordPresence.preview")}</p>
          <PresenceCard activity={off ? null : preview} nowMs={nowMs} />
        </div>
      </div>
      {saveError && (
        <p className="field-error dp-error" role="alert">
          {t("discordPresence.notSaved", { error: saveError })}
        </p>
      )}
    </Panel>
  );
}

/**
 * A card in the style of Discord's profile activity, built from design tokens
 * (not Discord's artwork). The button is a picture of Discord's button, not a
 * link: clicking it here does nothing.
 */
export function PresenceCard({ activity, nowMs }: { activity: Activity | null | undefined; nowMs: number }) {
  const t = useT();
  if (activity === undefined) {
    return (
      <div className="dp-card dp-card-empty">
        <p>{t("discordPresence.previewUnavailable")}</p>
      </div>
    );
  }
  if (activity === null) {
    return (
      <div className="dp-card dp-card-empty">
        <p>{t("discordPresence.nothingShown")}</p>
      </div>
    );
  }
  const badge = badgeKind(activity);
  const lines = [activity.details, activity.state].filter((l): l is string => Boolean(l));
  return (
    <figure className="dp-card" aria-label={t("discordPresence.previewLabel")}>
      <p className="dp-card-kicker">{t("discordPresence.playing")}</p>
      <div className="dp-card-row">
        <div className="dp-art" title={activity.assets.large_text}>
          <Monogram size={72} />
          {badge && (
            <span className={`dp-badge dp-badge-${badge}`} title={activity.assets.small_text}>
              {badge === "working" ? <ActivityIcon size={12} strokeWidth={3} aria-hidden /> : <Moon size={12} strokeWidth={3} aria-hidden />}
            </span>
          )}
        </div>
        <div className="dp-lines">
          <strong className="dp-name">AmericanAI</strong>
          {lines.map((l) => (
            <span key={l} className="dp-line">
              {l}
            </span>
          ))}
          {activity.timestamps && <span className="dp-line dp-elapsed">{formatElapsed(activity.timestamps.start, nowMs)}</span>}
        </div>
      </div>
      {activity.buttons?.map((b) => (
        <span key={b.label} className="dp-button" title={b.url}>
          {b.label}
        </span>
      ))}
      {badge && activity.assets.small_text && <figcaption className="dp-badge-text">{t("discordPresence.badge", { text: activity.assets.small_text })}</figcaption>}
    </figure>
  );
}

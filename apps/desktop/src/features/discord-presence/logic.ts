/** Pure logic for the Discord presence section. */
import type { Tone } from "@/components/ui";
import { localizeFields, t } from "@/lib/i18n";
import type { Activity, DetailLevel, PresenceSettings, PresenceStatus } from "./types";

export const DEFAULT_SETTINGS: PresenceSettings = {
  enabled: true,
  detail: "basic",
  show_elapsed_time: true,
  show_button: true,
};

export const DETAIL_OPTIONS: readonly { value: DetailLevel; label: string }[] = [
  { value: "basic", label: "Basic" },
  { value: "detailed", label: "Detailed" },
];
for (const o of DETAIL_OPTIONS) localizeFields(o as unknown as Record<string, unknown>, `discordPresence.detail.${o.value}`, ["label"]);

/** One line under each detail option, saying exactly what friends see. */
export function detailHint(detail: DetailLevel): string {
  return detail === "basic"
    ? t("discordPresence.hintBasic")
    : t("discordPresence.hintDetailed");
}

/** The connection status line. While off it says "Off" whatever the backend last reported. */
export function statusLine(enabled: boolean, status: PresenceStatus | null): { tone: Tone; text: string } {
  if (!enabled) return { tone: "neutral", text: t("discordPresence.off") };
  switch (status?.state) {
    case "connected":
      return { tone: "ok", text: t("discordPresence.connected") };
    case "not_running":
      return { tone: "neutral", text: t("discordPresence.notRunning") };
    case "refused":
      return { tone: "warn", text: t("discordPresence.refused", { message: status.message }) };
    case "connecting":
      return { tone: "accent", text: t("discordPresence.connecting") };
    case "off":
      // Just turned on; the service has not reported yet.
      return { tone: "accent", text: t("discordPresence.connecting") };
    default:
      return { tone: "neutral", text: t("discordPresence.checking") };
  }
}

/** Discord's elapsed format: "05:07" under an hour, "1:02:03" after. */
export function formatElapsed(startSecs: number, nowMs: number): string {
  const total = Math.max(0, Math.floor(nowMs / 1000 - startSecs));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const two = (n: number) => String(n).padStart(2, "0");
  return t("discordPresence.elapsed", { time: h > 0 ? `${h}:${two(m)}:${two(s)}` : `${two(m)}:${two(s)}` });
}

/** Which small badge the preview shows, from the activity's small image key. */
export function badgeKind(activity: Activity): "working" | "idle" | null {
  const key = activity.assets.small_image;
  return key === "working" || key === "idle" ? key : null;
}

/** Settings with one field changed. */
export function withChange<K extends keyof PresenceSettings>(s: PresenceSettings, key: K, value: PresenceSettings[K]): PresenceSettings {
  return { ...s, [key]: value };
}

export function sameSettings(a: PresenceSettings, b: PresenceSettings): boolean {
  return a.enabled === b.enabled && a.detail === b.detail && a.show_elapsed_time === b.show_elapsed_time && a.show_button === b.show_button;
}

/** A short summary of what is shared, for the section's description and screen readers. */
export function sharingSummary(s: PresenceSettings): string {
  if (!s.enabled) return t("discordPresence.nothingShared");
  const parts = [s.detail === "basic" ? t("discordPresence.shareBasic") : t("discordPresence.shareDetailed")];
  if (s.show_elapsed_time) parts.push(t("discordPresence.shareElapsed"));
  if (s.show_button) parts.push(t("discordPresence.shareButton"));
  const last = parts.pop();
  const list = parts.length ? t("discordPresence.listAnd", { items: parts.join(t("discordPresence.listSep")), last: last ?? "" }) : (last ?? "");
  return t("discordPresence.friendsSee", { list });
}

/** How often the status is re-read while the section is open. */
export const STATUS_POLL_MS = 5000;

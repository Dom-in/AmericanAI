/** Which settings belong together. No JSX; tested in `groups.test.ts`. */
export const SETTINGS_GROUPS = ["look", "alerts", "safety", "app"] as const;
export type SettingsGroup = (typeof SETTINGS_GROUPS)[number];

const GROUP_OF: Readonly<Record<string, SettingsGroup>> = {
  "settings-sec-language": "look",
  "settings-sec-appearance": "look",
  "settings-sec-pins": "look",
  "settings-sec-keys": "look",
  "settings-sec-voice": "app",
  "settings-sec-notify": "alerts",
  "settings-sec-phone": "alerts",
  "settings-sec-discord": "alerts",
  "settings-sec-lock": "safety",
  "settings-sec-data": "safety",
  "settings-sec-start": "app",
  "settings-sec-updates": "app",
  "settings-sec-about": "app",
};

/** A section nobody sorted yet shows under "This app", so a new one is never unreachable. */
export function groupOf(sectionId: string): SettingsGroup {
  return GROUP_OF[sectionId] ?? "app";
}

/** The group in the address (`/settings?tab=alerts`); anything else is the first. */
export function groupFrom(tab: string | null): SettingsGroup {
  return SETTINGS_GROUPS.find((g) => g === tab) ?? SETTINGS_GROUPS[0];
}

/** Groups that have at least one section, in the fixed order. */
export function groupsWith(sectionIds: readonly string[]): SettingsGroup[] {
  return SETTINGS_GROUPS.filter((g) => sectionIds.some((id) => groupOf(id) === g));
}

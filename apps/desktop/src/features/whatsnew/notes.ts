/**
 * The highlights shown once after an update, by version. Each entry is a list of
 * i18n keys in `whatsNew`, one short line each, translated into every language.
 * A version with no entry (a patch release, say) shows no popup.
 */
export const HIGHLIGHTS: Readonly<Record<string, readonly string[]>> = {
  // The rename leads; the limit-backup cost note stays next to the limit-backup line.
  "0.1.5": ["v0_1_5.rename", "v0_1_5.limitBackup", "v0_1_5.limitBackupCost", "v0_1_5.bossApp", "v0_1_5.anyModel", "v0_1_5.connections"].map((k) => `whatsNew.${k}`),
  "0.1.4": ["v0_1_4.autopilot", "v0_1_4.handOver", "v0_1_4.newCompany", "v0_1_4.cost"].map((k) => `whatsNew.${k}`),
  "0.1.3": ["v0_1_3.voice", "v0_1_3.knowledge", "v0_1_3.learned", "v0_1_3.files", "v0_1_3.bridge", "v0_1_3.mayDo"].map((k) => `whatsNew.${k}`),
  "0.1.2": ["v0_1_2.chat", "v0_1_2.start", "v0_1_2.plans", "v0_1_2.marketplace", "v0_1_2.discord", "v0_1_2.language"].map((k) => `whatsNew.${k}`),
};

export function highlightsFor(version: string): readonly string[] | null {
  const keys = HIGHLIGHTS[version];
  return keys && keys.length > 0 ? keys : null;
}

/** The GitHub release page of one version. */
export function releaseNotesUrl(version: string): string {
  return `https://github.com/Domin-Studio/RivoBot/releases/tag/v${version}`;
}

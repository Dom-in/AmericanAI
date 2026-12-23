/** Addresses and facts of Settings > About. The wording of the licence itself is in LICENSE. */
export const REPOSITORY = "https://github.com/Domin-Studio/RivoBot";

export const COPYRIGHT = "Copyright © 2026 Dom-in";
export const LICENCE_NAME = "GNU Affero General Public License, version 3 (AGPL-3.0-only)";
export const COMMERCIAL_LICENCE_URL = `${REPOSITORY}/blob/main/LICENSING.md`;
/** The same private form as in `.github/ISSUE_TEMPLATE/config.yml`. */
export const PRIVATE_SECURITY_REPORT_URL = `${REPOSITORY}/security/advisories/new`;

/** The commit a release was built from. A development build has no tag, so it gets the repository. */
export function sourceUrl(version: string | null, debug: boolean): string {
  return version === null || debug ? REPOSITORY : `${REPOSITORY}/tree/v${version}`;
}

/** Where the Marketplace logos come from. The page moves with the version, like the logos. */
export function logoRulesUrl(version: string | null, debug: boolean): string {
  return `${REPOSITORY}/blob/${version === null || debug ? "main" : `v${version}`}/docs/integrations/LOGOS.md`;
}

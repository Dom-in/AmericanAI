/**
 * Official logos of the services in the Apps tab, bundled with the app.
 *
 * A file in ./logos is found by the app's id: `<id>.svg` for both themes, or `<id>.light.svg`
 * and `<id>.dark.svg` (named after the theme they are shown on). An app without a file gets an
 * icon of what it does (glyphs.ts), so a new entry in apps.json never needs anything here.
 *
 * Only add a file after reading the owner's rules and recording them in
 * docs/integrations/LOGOS.md. Files stay exactly as downloaded; logos.test.ts checks both.
 */
const FILES = import.meta.glob<string>("./logos/*.svg", { query: "?url", import: "default", eager: true });

export interface AppLogoUrls {
  light: string;
  dark: string;
}

export function logosFrom(files: Record<string, string>): Map<string, AppLogoUrls> {
  const found = new Map<string, Partial<AppLogoUrls>>();
  for (const [path, url] of Object.entries(files)) {
    const match = /([^/]+?)(?:\.(light|dark))?\.svg$/.exec(path);
    const id = match?.[1];
    if (!id) continue;
    const theme = match[2] as keyof AppLogoUrls | undefined;
    found.set(id, { ...found.get(id), ...(theme ? { [theme]: url } : { light: url, dark: url }) });
  }
  // Half a pair would be unreadable on the other theme, so it counts as no logo.
  return new Map([...found].filter((e): e is [string, AppLogoUrls] => !!e[1].light && !!e[1].dark));
}

const LOGOS = logosFrom(FILES);

export function logoOf(appId: string): AppLogoUrls | null {
  return LOGOS.get(appId) ?? null;
}

const TILE_HUES = 6;

/** The colour of an app's tile (--tile-0 to --tile-5): always the same for the same app. */
export function tileHue(appId: string): number {
  let sum = 0;
  for (const ch of appId) sum = (sum * 31 + (ch.codePointAt(0) ?? 0)) % 9973;
  return sum % TILE_HUES;
}

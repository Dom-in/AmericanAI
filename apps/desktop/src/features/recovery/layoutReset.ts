/**
 * What "Reset the layout" clears in this window's storage: how things look and how wide they are.
 * A list of what may go, not of what stays, so that anything stored later (drafts, the chosen
 * language or company, finished setup steps) is kept unless it is added here on purpose.
 */
const LAYOUT_KEYS: readonly string[] = ["aai.appearance", "aai.comfort", "aai.display", "aai.nav.open", "aai.runDensity", "aai.today.open"];
const LAYOUT_PREFIXES: readonly string[] = ["aai.split."];

export function isLayoutKey(key: string): boolean {
  return LAYOUT_KEYS.includes(key) || LAYOUT_PREFIXES.some((p) => key.startsWith(p));
}

/** Removes the layout entries and returns their keys. */
export function clearStoredLayout(storage: Storage): string[] {
  const keys = Array.from({ length: storage.length }, (_, i) => storage.key(i)).filter((k): k is string => k !== null && isLayoutKey(k));
  for (const key of keys) storage.removeItem(key);
  return keys;
}

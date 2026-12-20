/**
 * The licences of other software, made by tools/third-party-notices.mjs. About 1 MB, so it is its
 * own chunk inside the app and is read only when someone opens the list. Never from the internet.
 */
export interface NoticePackage {
  from: "Rust" | "npm" | "other";
  name: string;
  version: string;
  /** The licence expression the package gives. */
  licence: string;
  /** Set when not every licence it offers fits ours: the one we use. */
  use?: string;
  /** The package leaves its licence text out; `texts` holds the standard one. */
  standard?: boolean;
  authors: string[];
  url: string;
  /** Positions in `Notices.texts`. */
  texts: number[];
}

export interface Notices {
  packages: NoticePackage[];
  texts: string[];
}

// A glob, not an import: the file is not in the repository, and a plain development start lacks it.
const files = import.meta.glob<{ default: Notices }>("./third-party.generated.json");

/** Null when this build was made without the list. */
export async function loadNotices(): Promise<Notices | null> {
  const load = Object.values(files)[0];
  return load ? (await load()).default : null;
}

export async function loadLicence(): Promise<string> {
  return (await import("../../../../../LICENSE?raw")).default;
}

/** Packages whose name or licence contains the words typed, in any order. */
export function filterPackages(packages: readonly NoticePackage[], query: string): readonly NoticePackage[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return packages;
  return packages.filter((p) => {
    const text = `${p.name} ${p.version} ${p.licence}`.toLowerCase();
    return words.every((w) => text.includes(w));
  });
}

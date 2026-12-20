/**
 * Colours of the avatar family. They are artwork, like the brand mark: the same in the dark and
 * light theme, because a person must not change colour when the theme does.
 *
 * Rules, held by avatar.test.ts:
 * - every ground holds 3:1 on every surface a list row uses, in both themes;
 * - every plumage holds 3:1 on every ground, so the bird itself always reads;
 * - nothing comes close to a status colour or to the orange of the owner's messages, so an avatar
 *   never looks like a warning, a result or something the owner said.
 */
export const GROUNDS = {
  olive: "#888228",
  moss: "#5f8546",
  teal: "#0e8e84",
  lagoon: "#1b84a9",
  indigo: "#6f71d5",
  violet: "#9a66d8",
  orchid: "#b94fbd",
  mulberry: "#cb558c",
  slate: "#748192",
  plum: "#937188",
} as const;

export const INK = "#24222e";
export const CREAM = "#f8f1e3";

/** Body colours. `trims` are the crest, beak and marking colours that stay visible on that body. */
export const PLUMAGE = {
  cream: { body: CREAM, trims: ["lemon", "pink", "aqua", "ink"] },
  ink: { body: INK, trims: ["lemon", "pink", "aqua", "lilac"] },
  lemon: { body: "#f8e896", trims: ["pink", "aqua", "lilac", "ink"] },
  mint: { body: "#c6eee5", trims: ["lemon", "pink", "lilac", "ink"] },
  blush: { body: "#fbd8e6", trims: ["lemon", "aqua", "lilac", "ink"] },
  lilac: { body: "#e5dcfe", trims: ["lemon", "pink", "aqua", "ink"] },
  sky: { body: "#cfe5f8", trims: ["lemon", "pink", "lilac", "ink"] },
} as const satisfies Record<string, { body: string; trims: readonly TrimName[] }>;

export const TRIMS = {
  lemon: "#ffe987",
  pink: "#ffc4da",
  aqua: "#a6ecee",
  lilac: "#d6c9ff",
  ink: INK,
} as const;

export type GroundName = keyof typeof GROUNDS;
export type PlumageName = keyof typeof PLUMAGE;
export type TrimName = keyof typeof TRIMS;

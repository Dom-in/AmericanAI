/**
 * Colours of the avatar family. They are artwork, like the brand mark: the same in the dark and
 * light theme, because a person must not change colour when the theme does.
 *
 * Rules, held by avatar.test.ts:
 * - every ground holds 3:1 on every surface a list row uses, in both themes;
 * - every face holds 3:1 on every ground, so the robot itself always reads;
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

/**
 * Face colours of a robot, also the walls of a workshop. `trims` are the antenna light, ear and
 * marking colours that stay visible on that face.
 */
export const FACES = {
  cream: { face: CREAM, trims: ["lemon", "pink", "aqua", "ink"] },
  ink: { face: INK, trims: ["lemon", "pink", "aqua", "lilac"] },
  lemon: { face: "#f8e896", trims: ["pink", "aqua", "lilac", "ink"] },
  mint: { face: "#c6eee5", trims: ["lemon", "pink", "lilac", "ink"] },
  blush: { face: "#fbd8e6", trims: ["lemon", "aqua", "lilac", "ink"] },
  lilac: { face: "#e5dcfe", trims: ["lemon", "pink", "aqua", "ink"] },
  sky: { face: "#cfe5f8", trims: ["lemon", "pink", "lilac", "ink"] },
} as const satisfies Record<string, { face: string; trims: readonly TrimName[] }>;

export const TRIMS = {
  lemon: "#ffe987",
  pink: "#ffc4da",
  aqua: "#a6ecee",
  lilac: "#d6c9ff",
  ink: INK,
} as const;

export type GroundName = keyof typeof GROUNDS;
export type FaceName = keyof typeof FACES;
export type TrimName = keyof typeof TRIMS;

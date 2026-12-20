import { GROUNDS, PLUMAGE, type GroundName, type PlumageName, type TrimName } from "./palette";

export const BODIES = ["finch", "heron", "robin", "gull", "parrot", "swan", "eagle"] as const;
export const BEAKS = ["cone", "needle", "hook", "spoon", "toucan", "sickle"] as const;
export const CRESTS = ["none", "swept", "crown", "curl", "puff", "comb", "plumes"] as const;
export const MARKINGS = ["none", "cheek", "bib", "cap", "stripe", "collar", "speckles"] as const;
export const EYES = ["dot", "ring", "smile"] as const;

export const ROOFS = ["gable", "arch", "slant", "twin"] as const;
export const DOORS = ["round", "arch", "pair", "diamond"] as const;
export const WALLS = ["plain", "boards", "band", "base"] as const;

export interface BirdTraits {
  ground: GroundName;
  plumage: PlumageName;
  trim: TrimName;
  body: (typeof BODIES)[number];
  beak: (typeof BEAKS)[number];
  crest: (typeof CRESTS)[number];
  marking: (typeof MARKINGS)[number];
  eye: (typeof EYES)[number];
}

export interface HouseTraits {
  ground: GroundName;
  plumage: PlumageName;
  trim: TrimName;
  roof: (typeof ROOFS)[number];
  door: (typeof DOORS)[number];
  wall: (typeof WALLS)[number];
}

/** FNV-1a with a final mix, so ids that differ in one character land far apart. Not for security. */
export function hash(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 0x01000193);
  h = Math.imul(h ^ (h >>> 16), 0x85ebca6b);
  h = Math.imul(h ^ (h >>> 13), 0xc2b2ae35);
  return (h ^ (h >>> 16)) >>> 0;
}

/** Each trait has its own hash, so adding a trait later never changes the ones a person already has. */
const pick = <T>(id: string, trait: string, from: readonly T[]): T => from[hash(`${trait}:${id}`) % from.length]!;

const GROUND_NAMES = Object.keys(GROUNDS) as GroundName[];
const PLUMAGE_NAMES = Object.keys(PLUMAGE) as PlumageName[];

// The lists above are a promise: reordering or extending one changes the face of every employee.
// avatar.test.ts pins a few ids so that cannot happen by accident.
export function birdTraits(id: string): BirdTraits {
  const plumage = pick(id, "plumage", PLUMAGE_NAMES);
  return {
    ground: pick(id, "ground", GROUND_NAMES),
    plumage,
    trim: pick<TrimName>(id, "trim", PLUMAGE[plumage].trims),
    body: pick(id, "body", BODIES),
    beak: pick(id, "beak", BEAKS),
    crest: pick(id, "crest", CRESTS),
    marking: pick(id, "marking", MARKINGS),
    eye: pick(id, "eye", EYES),
  };
}

export function houseTraits(id: string): HouseTraits {
  const plumage = pick(id, "house-plumage", PLUMAGE_NAMES);
  return {
    ground: pick(id, "house-ground", GROUND_NAMES),
    plumage,
    trim: pick<TrimName>(id, "house-trim", PLUMAGE[plumage].trims),
    roof: pick(id, "roof", ROOFS),
    door: pick(id, "door", DOORS),
    wall: pick(id, "wall", WALLS),
  };
}

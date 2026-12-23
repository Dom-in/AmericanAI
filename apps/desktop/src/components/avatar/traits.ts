import { FACES, GROUNDS, type FaceName, type GroundName, type TrimName } from "./palette";

export const HEADS = ["square", "round", "wide", "tall", "capsule", "hex"] as const;
export const ANTENNAS = ["dot", "double", "bent", "none", "coil"] as const;
export const EYES = ["dots", "ovals", "visor", "cyclops", "happy", "square"] as const;
export const MOUTHS = ["none", "line", "grille", "smile", "o"] as const;
export const SIDES = ["none", "bolts", "ears", "fins", "phones"] as const;
export const MARKINGS = ["none", "cheeks", "brow", "panel"] as const;

export const ROOFS = ["flat", "saw", "gable", "dome"] as const;
export const WINDOWS = ["wide", "pair", "port", "strip"] as const;
export const MASTS = ["dot", "dish", "twin", "beacon"] as const;
export const DOORS = ["roller", "plain", "arch"] as const;

export interface RobotTraits {
  ground: GroundName;
  face: FaceName;
  trim: TrimName;
  head: (typeof HEADS)[number];
  antenna: (typeof ANTENNAS)[number];
  eyes: (typeof EYES)[number];
  mouth: (typeof MOUTHS)[number];
  sides: (typeof SIDES)[number];
  marking: (typeof MARKINGS)[number];
}

export interface WorkshopTraits {
  ground: GroundName;
  face: FaceName;
  /** The colour of the lit windows and the antenna light: never ink, the light is on. */
  light: TrimName;
  roof: (typeof ROOFS)[number];
  window: (typeof WINDOWS)[number];
  mast: (typeof MASTS)[number];
  door: (typeof DOORS)[number];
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
const FACE_NAMES = Object.keys(FACES) as FaceName[];

// The lists above are a promise: reordering or extending one changes the face of every employee.
// avatar.test.ts pins a few ids so that cannot happen by accident.
export function robotTraits(id: string): RobotTraits {
  const face = pick(id, "robot-face", FACE_NAMES);
  return {
    ground: pick(id, "robot-ground", GROUND_NAMES),
    face,
    trim: pick<TrimName>(id, "robot-trim", FACES[face].trims),
    head: pick(id, "head", HEADS),
    antenna: pick(id, "antenna", ANTENNAS),
    eyes: pick(id, "eyes", EYES),
    mouth: pick(id, "mouth", MOUTHS),
    sides: pick(id, "sides", SIDES),
    marking: pick(id, "robot-marking", MARKINGS),
  };
}

export function workshopTraits(id: string): WorkshopTraits {
  const face = pick(id, "workshop-face", FACE_NAMES);
  return {
    ground: pick(id, "workshop-ground", GROUND_NAMES),
    face,
    light: pick<TrimName>(id, "workshop-light", FACES[face].trims.filter((t) => t !== "ink")),
    roof: pick(id, "workshop-roof", ROOFS),
    window: pick(id, "workshop-window", WINDOWS),
    mast: pick(id, "workshop-mast", MASTS),
    door: pick(id, "workshop-door", DOORS),
  };
}

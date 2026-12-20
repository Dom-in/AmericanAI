/** Pinned conversations first. Unit tested in `pins.test.ts`. */

/** Splits rows into the pinned ones, in the order they were pinned, and the rest in their own order. */
export function splitPinned<T extends { employee_id: string }>(rows: readonly T[], pins: readonly string[]): { pinned: T[]; rest: T[] } {
  const byId = new Map(rows.map((r) => [r.employee_id, r]));
  const pinned = pins.flatMap((id) => byId.get(id) ?? []);
  const taken = new Set(pinned.map((r) => r.employee_id));
  return { pinned, rest: rows.filter((r) => !taken.has(r.employee_id)) };
}

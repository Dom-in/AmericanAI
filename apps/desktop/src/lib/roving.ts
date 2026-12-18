/**
 * Roving tabindex for single-select groups (radio groups, swatches, template pickers).
 * The group is one Tab stop; the arrow keys move and select, Home and End go to the ends.
 */
import { useRef, type KeyboardEvent } from "react";

export type Orientation = "horizontal" | "vertical" | "both";

const NEXT: Record<Orientation, readonly string[]> = {
  horizontal: ["ArrowRight"],
  vertical: ["ArrowDown"],
  both: ["ArrowRight", "ArrowDown"],
};
const PREV: Record<Orientation, readonly string[]> = {
  horizontal: ["ArrowLeft"],
  vertical: ["ArrowUp"],
  both: ["ArrowLeft", "ArrowUp"],
};

/**
 * The index a key moves to, or null when the key is not a roving key (let it through).
 * Wraps at both ends and skips items for which `isDisabled` returns true.
 */
export function rovingTarget(key: string, index: number, count: number, orientation: Orientation = "both", isDisabled: (i: number) => boolean = () => false): number | null {
  if (count <= 0) return null;
  const usable = (i: number) => !isDisabled(i);
  const scan = (from: number, step: 1 | -1): number | null => {
    for (let n = 0, i = from; n < count; n++, i = (i + step + count) % count) if (usable(i)) return i;
    return null;
  };
  if (key === "Home") return scan(0, 1);
  if (key === "End") return scan(count - 1, -1);
  if (NEXT[orientation].includes(key)) return scan((index + 1) % count, 1);
  if (PREV[orientation].includes(key)) return scan((index - 1 + count) % count, -1);
  return null;
}

/** Which item carries tabIndex 0: the selected one, else the first usable one. */
export function tabStopIndex(selectedIndex: number, count: number, isDisabled: (i: number) => boolean = () => false): number {
  if (selectedIndex >= 0 && selectedIndex < count && !isDisabled(selectedIndex)) return selectedIndex;
  for (let i = 0; i < count; i++) if (!isDisabled(i)) return i;
  return -1;
}

interface RovingOptions {
  count: number;
  selectedIndex: number;
  /** Called with the index the user moved to; radio groups select on move. */
  onMove: (index: number) => void;
  orientation?: Orientation;
  isDisabled?: (i: number) => boolean;
}

/** Props for each item of a roving group: spread `itemProps(i)` on the i-th radio. */
export function useRoving({ count, selectedIndex, onMove, orientation = "both", isDisabled }: RovingOptions) {
  const items = useRef<(HTMLElement | null)[]>([]);
  const stop = tabStopIndex(selectedIndex, count, isDisabled);
  return (i: number) => ({
    ref: (el: HTMLElement | null) => {
      items.current[i] = el;
    },
    tabIndex: i === stop ? 0 : -1,
    onKeyDown: (e: KeyboardEvent<HTMLElement>) => {
      if (e.altKey || e.ctrlKey || e.metaKey) return;
      const next = rovingTarget(e.key, i, count, orientation, isDisabled);
      if (next == null) return;
      e.preventDefault();
      items.current[next]?.focus();
      onMove(next);
    },
  });
}

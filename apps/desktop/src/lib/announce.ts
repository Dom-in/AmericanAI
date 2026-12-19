import { hasMessage, t } from "@/lib/i18n";
/**
 * App-wide screen-reader announcements. `announce()` can be called from anywhere;
 * every mounted <Announcer> (one in the shell, one inside each open modal, since a
 * modal makes the rest of the page inert) writes it into its persistent live region.
 */
export type Politeness = "polite" | "assertive";

export interface Announcement {
  id: number;
  text: string;
  politeness: Politeness;
}

type Listener = (announcement: Announcement) => void;

const listeners = new Set<Listener>();
let sequence = 0;

/** Announce `text` to screen-reader users. Empty text is ignored. */
export function announce(text: string, politeness: Politeness = "polite"): void {
  const clean = text.replace(/\s+/g, " ").trim();
  if (!clean) return;
  const announcement = { id: ++sequence, text: clean, politeness };
  for (const listener of listeners) listener(announcement);
}

export function subscribeAnnouncements(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/**
 * The text to write into the live region. Saying the same thing twice must still
 * change the region's content, so every other announcement gets a trailing no-break space.
 */
export function regionText(announcement: Announcement): string {
  return announcement.id % 2 === 0 ? `${announcement.text}\u00a0` : announcement.text;
}

/** How long an announcement stays in the region, so it is not re-read later while browsing. */
export const ANNOUNCE_CLEAR_MS = 7000;

/**
 * Announces only the last value pushed within `delayMs`: for counts that change on
 * every keystroke, such as search results.
 */
export function debouncedAnnouncer(delayMs: number, politeness: Politeness = "polite") {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let last = "";
  return {
    push(text: string) {
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => {
        timer = undefined;
        if (text === last) return;
        last = text;
        announce(text, politeness);
      }, delayMs);
    },
    cancel() {
      if (timer) clearTimeout(timer);
      timer = undefined;
      last = "";
    },
  };
}

/** Plain-language count for result lists. */
export function resultCountText(count: number, noun = "result"): string {
  const key = `lib.count.${noun}`;
  if (hasMessage(key)) return t(key, { count });
  if (count === 0) return `No ${noun}s`;
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

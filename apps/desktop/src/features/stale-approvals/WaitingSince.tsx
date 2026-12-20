import { useEffect, useState } from "react";
import type { IsoDateTime } from "@/lib/api";
import { formatDateTime } from "@/lib/format";
import { isLongWait, waitingText } from "./waiting";

/**
 * "Waiting since 14:05 (3 h ago)" for anything that waits for the owner; kept current while it
 * is on screen. `since` is the time on the item's record. A long wait is marked, never acted on.
 */
export function WaitingSince({ since }: { since: IsoDateTime }) {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 60_000);
    return () => clearInterval(timer);
  }, []);
  return (
    <time dateTime={since} title={formatDateTime(since)} className={isLongWait(since, now) ? "tone-warn" : undefined}>
      {waitingText(since, now)}
    </time>
  );
}

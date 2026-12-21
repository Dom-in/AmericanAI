/** When a message was sent: a short local time, with the full date when the pointer rests on it. */
import { cx } from "@/components/ui";
import type { IsoDateTime } from "@/lib/api";
import { formatClock, formatDateTime, formatSentAt } from "@/lib/format";
import { useT } from "@/lib/i18n";

interface Props {
  at: IsoDateTime;
  /** Only the clock, where the list already shows the day above the message. */
  clock?: boolean;
  className?: string;
}

export function SentAt({ at, clock = false, className }: Props) {
  // Re-rendered when the language changes, so the format follows it.
  useT();
  return (
    <time className={cx("num", className)} dateTime={at} title={formatDateTime(at)}>
      {clock ? formatClock(at) : formatSentAt(at)}
    </time>
  );
}

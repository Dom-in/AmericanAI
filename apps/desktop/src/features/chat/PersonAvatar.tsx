import { EmployeeAvatar } from "@/components/avatar";
import { StatusDot, cx } from "@/components/ui";
import type { ChatActivity } from "@/lib/api-chat";
import { formatInt } from "@/lib/format";
import { useT } from "@/lib/i18n";
import { presenceText } from "./people";

interface Props {
  /** The employee id: the same one shows the same robot on every screen. */
  id: string;
  name: string;
  size?: "sm" | "lg" | "xl";
  /** The name is not written beside the picture, so it is spoken. */
  speakName?: boolean;
  activity?: ChatActivity;
  unread?: number;
}

/**
 * An employee's picture with, at its corner, the one thing that matters most: unread
 * messages, else that they wait for the owner, else that they are working.
 */
export function PersonAvatar({ id, name, size = "sm", speakName = false, activity, unread = 0 }: Props) {
  const t = useT();
  const presence = activity?.presence ?? "idle";
  return (
    <span className={cx("chat-avatar", `chat-avatar-${size}`)}>
      <EmployeeAvatar id={id} name={name} size={size} decorative={!speakName} />
      {unread > 0 ? (
        <span className="chat-avatar-count num">
          <span aria-hidden>{unread > 99 ? "99+" : formatInt(unread)}</span>
          <span className="sr-only">{t("chat.unreadCount", { count: unread })}</span>
        </span>
      ) : presence === "waiting_for_you" && activity ? (
        <StatusDot tone="warn" label={presenceText(activity)} className="chat-avatar-mark" />
      ) : presence === "working" && activity ? (
        <span className="chat-avatar-mark chat-avatar-working">
          <WorkingDots />
          <span className="sr-only">{presenceText(activity)}</span>
        </span>
      ) : null}
    </span>
  );
}

/** Three quiet dots: someone is at work right now. Still when motion is reduced. */
export function WorkingDots() {
  return (
    <span className="chat-dots" aria-hidden>
      <span />
      <span />
      <span />
    </span>
  );
}

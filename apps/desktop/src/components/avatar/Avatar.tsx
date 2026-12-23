import type { ReactNode } from "react";
import { Robot } from "./Robot";
import { Workshop } from "./Workshop";
import { t } from "@/lib/i18n";
import "./avatar.css";

/** 16, 20, 28, 40, 48 and 96 px. */
export type AvatarSize = "xs" | "sm" | "md" | "row" | "lg" | "xl";

export interface AvatarPerson {
  /** The employee id: it decides the picture. */
  id: string;
  name: string;
}

interface StateProps {
  size?: AvatarSize;
  /** Real unread messages. 0 or undefined shows nothing. */
  unread?: number;
  /** Someone here is working right now. */
  working?: boolean;
  /** The name is already written beside the avatar: leave it out of the spoken text. State is still spoken. */
  decorative?: boolean;
}

const isSmall = (size: AvatarSize) => size === "xs" || size === "sm";

/** Badge text: "99+" above 99. The exact number is in the spoken text. */
const badgeText = (count: number) => (count > 99 ? "99+" : String(count));

/** What a screen reader hears: the name, then the state in words. */
export function avatarText(name: string | null, { unread = 0, working = false }: Pick<StateProps, "unread" | "working">): string {
  return [name, working ? t("avatar.working") : null, unread > 0 ? t("avatar.unread", { count: unread }) : null].filter(Boolean).join(", ");
}

function Frame({ shape, size, name, unread = 0, working, decorative, children }: StateProps & { shape: "person" | "company" | "group"; size: AvatarSize; name: string; children: ReactNode }) {
  const text = avatarText(decorative ? null : name, { unread, working });
  return (
    <span className={`ava ava-${shape} ava-${size}${working ? " ava-working" : ""}`}>
      {children}
      {unread > 0 && (
        <span className={isSmall(size) ? "ava-badge ava-badge-dot" : "ava-badge"} aria-hidden>
          {isSmall(size) ? null : badgeText(unread)}
        </span>
      )}
      {text && <span className="sr-only">{text}</span>}
    </span>
  );
}

/** One employee. The same id gives the same robot, on every screen and every PC. */
export function EmployeeAvatar({ id, name, size = "md", ...state }: AvatarPerson & StateProps) {
  return (
    <Frame shape="person" size={size} name={name} {...state}>
      <Robot id={id} bold={isSmall(size)} />
    </Frame>
  );
}

/** Stands in while nobody is known: a quiet tile, never an invented face. Decorative. */
export function UnknownAvatar({ size = "md" }: { size?: AvatarSize }) {
  return (
    <span className={`ava ava-unknown ava-${size}`} aria-hidden>
      ?
    </span>
  );
}

/** One company: a workshop on a square tile. */
export function CompanyAvatar({ id, name, size = "md", ...state }: AvatarPerson & StateProps) {
  return (
    <Frame shape="company" size={size} name={name} {...state}>
      <Workshop id={id} />
    </Frame>
  );
}

function groupName(people: readonly AvatarPerson[], shown: number): string {
  const names = people.slice(0, shown).map((p) => p.name).join(", ");
  const rest = people.length - shown;
  return rest > 0 ? `${names} ${t("avatar.more", { count: rest })}` : names;
}

/**
 * Several employees in the space of one avatar, for a team or group conversation: one, two or three
 * robots; from four people on, two robots and "+N". `name` is the spoken name of the group; without
 * it the members are named.
 */
export function GroupAvatar({ people, name, size = "row", ...state }: StateProps & { people: readonly AvatarPerson[]; name?: string }) {
  // Below 40px a "+N" cannot be read, so three robots are shown and the text carries the rest.
  const room = size === "row" || size === "lg" || size === "xl";
  const shown = people.length > 3 && room ? 2 : Math.min(people.length, 3);
  const rest = people.length - shown;
  return (
    <Frame shape="group" size={size} name={name ?? groupName(people, 3)} {...state}>
      <span className={`ava-cluster ava-cluster-${rest > 0 && room ? 3 : shown}`} aria-hidden>
        {people.slice(0, shown).map((p) => (
          <span key={p.id}>
            <Robot id={p.id} bold={size !== "xl"} />
          </span>
        ))}
        {rest > 0 && room && <span className="ava-more">{`+${Math.min(rest, 99)}`}</span>}
      </span>
    </Frame>
  );
}

/** Employees side by side, overlapping: who took part. After `max` robots the rest become "+N". */
export function AvatarStack({ people, max = 4, size = "sm", decorative }: { people: readonly AvatarPerson[]; max?: number; size?: AvatarSize; decorative?: boolean }) {
  const rest = people.length - max;
  return (
    <span className={`ava-stack ava-stack-${size}`}>
      {people.slice(0, max).map((p) => (
        <span key={p.id} className={`ava ava-person ava-${size}`} aria-hidden>
          <Robot id={p.id} bold={isSmall(size)} />
        </span>
      ))}
      {rest > 0 && (
        <span className="ava-stack-more" aria-hidden>
          +{rest}
        </span>
      )}
      {!decorative && people.length > 0 && <span className="sr-only">{groupName(people, Math.min(max, people.length))}</span>}
    </span>
  );
}

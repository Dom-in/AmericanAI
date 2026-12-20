/**
 * The avatar family. An employee is a bird seen from the side, a company is a birdhouse.
 *
 *   <EmployeeAvatar id={e.id} name={e.name} size="row" unread={3} working decorative />
 *   <CompanyAvatar id={c.id} name={c.name} />
 *   <GroupAvatar people={team} name="Launch" unread={2} />   several people in the space of one
 *   <AvatarStack people={members} max={4} size="sm" />       side by side
 *
 * Pass `decorative` when the name is written beside the picture. `working` and `unread` must come
 * from real data; both are spoken as words. On a surface other than --bg-surface set `--ava-gap`
 * to that colour, so the gap between overlapping birds matches.
 */
export { AvatarStack, CompanyAvatar, EmployeeAvatar, GroupAvatar, UnknownAvatar, avatarText, type AvatarPerson, type AvatarSize } from "./Avatar";
export { Bird } from "./Bird";
export { House } from "./House";

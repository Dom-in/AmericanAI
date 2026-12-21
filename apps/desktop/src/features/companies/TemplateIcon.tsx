import { BookOpen, Building2, Code, FlaskConical, Gamepad2, GitBranch, GraduationCap, Laptop, MapPin, Store, User, Video, type LucideIcon } from "lucide-react";

/** The picture for each icon word a built-in template names (`CompanyTemplate.icon`). */
export const TEMPLATE_ICONS: Record<string, LucideIcon> = {
  book: BookOpen,
  branch: GitBranch,
  code: Code,
  flask: FlaskConical,
  gamepad: Gamepad2,
  graduation: GraduationCap,
  laptop: Laptop,
  "map-pin": MapPin,
  person: User,
  store: Store,
  video: Video,
};

/** A template's icon; a plain building for a word the app does not know (or none). Decorative: the name beside it says what it is. */
export function TemplateIcon({ icon, size = 18 }: { icon?: string | null; size?: number }) {
  const Icon = (icon && TEMPLATE_ICONS[icon]) || Building2;
  return <Icon className="template-icon" size={size} aria-hidden="true" />;
}

/** What going back to a version changes. Pure, so it is unit tested. */
import type { ApprovedVersion } from "@/lib/api-skill-versions";
import { permissionItems } from "@/lib/extensions";

export interface RestoreChanges {
  /** Allowed again, in words. The part the owner must not miss. */
  regained: string[];
  lost: string[];
  /** Skills only the older version has, and skills only the installed one has. */
  skillsBack: string[];
  skillsGone: string[];
}

export function restoreChanges(target: ApprovedVersion, installed: ApprovedVersion | undefined): RestoreChanges {
  const now = installed?.skills ?? [];
  return {
    regained: permissionItems(target.regained).map((i) => i.label),
    lost: permissionItems(target.lost).map((i) => i.label),
    skillsBack: target.skills.filter((s) => !now.includes(s)),
    skillsGone: now.filter((s) => !target.skills.includes(s)),
  };
}

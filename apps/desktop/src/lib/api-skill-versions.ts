/**
 * Earlier approved versions of a skill package (aai-app
 * extensions/skill_versions.rs). Same mirroring rules as `api.ts`.
 */
import { call, type IsoDateTime } from "./api";
import type { SkillPackage, SkillPermissions } from "./api-extensions";

/** `ApprovedVersion`: the installed version, or one kept to go back to. */
export interface ApprovedVersion {
  version: string;
  installed: boolean;
  restorable: boolean;
  approved_at: IsoDateTime | null;
  approved_by: string | null;
  content_hash: string;
  /** What was granted to this version. */
  granted: SkillPermissions;
  /** Allowed again after a restore, not allowed now. */
  regained: SkillPermissions;
  /** Allowed now, not allowed after a restore. */
  lost: SkillPermissions;
  skills: string[];
}

export const skillVersionsApi = {
  list: (packageId: string) => call<ApprovedVersion[]>("skill_versions", { packageId }),
  /** Bound to what was shown: the version's content hash and its grant. */
  restore: (packageId: string, v: ApprovedVersion) => call<SkillPackage>("skill_version_restore", { packageId, version: v.version, contentHash: v.content_hash, granted: v.granted }),
} as const;

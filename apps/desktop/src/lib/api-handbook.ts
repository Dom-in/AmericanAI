/**
 * The company handbook (aai-workforce handbook.rs; aai-app handbook.rs).
 * Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type IsoDateTime } from "./api";

/** `HandbookVersion`. */
export interface HandbookVersion {
  company_id: CompanyId;
  version: number;
  /** Empty when this save cleared the handbook. */
  body: string;
  note: string | null;
  author: string;
  created_at: IsoDateTime;
}

/** `CompanyHandbook`: every version, newest first. */
export interface CompanyHandbook {
  company_id: CompanyId;
  versions: HandbookVersion[];
  max_chars: number;
  note_max_chars: number;
}

/** `HandbookSave`. */
export interface HandbookSave {
  body: string;
  note: string | null;
  /** The version being edited; `null` when there was none. */
  base_version: number | null;
}

export const handbookApi = {
  get: (companyId: CompanyId) => call<CompanyHandbook>("company_handbook", { companyId }),
  save: (companyId: CompanyId, save: HandbookSave) => call<HandbookVersion>("company_handbook_save", { companyId, save }),
} as const;

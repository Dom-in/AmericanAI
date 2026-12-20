/**
 * A company's stored safety switches (aai-app company_settings.rs; src-tauri
 * commands/settings.rs `company_safety_settings_get`). Same mirroring rules as
 * `api.ts`. They are changed with `budgetApi.setAllowUnpriced` and
 * `grantsApi.setForbidStanding`, which authorise and audit the change.
 */
import { call, type CompanyId } from "./api";

/** `CompanySafetySettings`. */
export interface CompanySafetySettings {
  /** Unattended work may go on under a money cap when some prices are unknown. Default false. */
  allow_unpriced: boolean;
  /** Standing approval grants are forbidden in this company. Default false. */
  forbid_standing_grants: boolean;
}

export const companySettingsApi = {
  safety: (companyId: CompanyId) => call<CompanySafetySettings>("company_safety_settings_get", { companyId }),
};

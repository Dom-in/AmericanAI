/**
 * "Use your own account": signing in to a vendor's own app (src-tauri
 * commands/vendor_sign_in.rs over `aai_app::ext_agents::sign_in`). The sign-in
 * happens on the vendor's website through the vendor's app; no password, code,
 * token or email address ever reaches this screen. Same mirroring rules as
 * `api.ts` (snake_case, `Option` as null).
 */
import { call, type IsoDateTime } from "./api";

/** Who pays: the owner's plan, an API key, another provider, or not reported. */
export type Billing = "plan" | "api_key" | "other_provider" | "not_reported";

export type AccountState =
  | { state: "not_installed" }
  | { state: "signed_out" }
  | { state: "signed_in"; billing: Billing; ends_at: IsoDateTime | null }
  | { state: "unknown" };

export type SignInVia = "browser" | "window";
export type SignInResult = "signed_in" | "cancelled" | "stopped" | "timed_out" | "offline" | "not_finished" | "unconfirmed" | "failed";
export type VendorPage = "install" | "terms" | "api_key";

/** `aai_app::ext_agents::VendorSignInView`. */
export interface VendorSignInView {
  agent_id: string;
  vendor: string;
  app: string;
  /** Whose account it is, as plain text ("Claude"). */
  account_name: string;
  opens_browser: boolean;
  installed: boolean;
  /** null while a sign-in runs: it is not asked then. */
  account: AccountState | null;
  running: { via: SignInVia; until: IsoDateTime } | null;
  last: SignInResult | null;
  in_use: boolean;
  can_sign_out: boolean;
  has_api_key_page: boolean;
  default_for_new: boolean;
  employees_allowed: boolean;
}

export const vendorSignInApi = {
  list: () => call<VendorSignInView[]>("vendor_sign_ins"),
  get: (id: string) => call<VendorSignInView>("vendor_sign_in", { id }),
  start: (id: string, via: SignInVia) => call<VendorSignInView>("vendor_sign_in_start", { id, via }),
  cancel: (id: string) => call<VendorSignInView>("vendor_sign_in_cancel", { id }),
  signOut: (id: string) => call<VendorSignInView>("vendor_sign_out", { id }),
  /** New employees work through this app; null puts them on AmericanAI's own engine again. */
  setDefault: (id: string | null) => call<null>("vendor_set_default", { id }),
  /** The address comes from the backend; only the vendor's own pages open. */
  openPage: (id: string, page: VendorPage) => call<null>("vendor_open_page", { id, page }),
};

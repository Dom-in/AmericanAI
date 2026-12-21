/**
 * "Continue with ChatGPT" (src-tauri commands/chatgpt.rs over
 * `aai_gateway::chatgpt`). The sign-in happens on OpenAI's website in the
 * user's browser; no token, code or address ever reaches the screens. Same
 * mirroring rules as `api.ts`.
 */
import { call, type AccountId, type IsoDateTime } from "./api";

/** `aai_gateway::chatgpt::PlanState`: what OpenAI last answered. */
export type ChatGptPlanState = "ready" | "plan_not_allowed" | "signed_out" | "not_eligible" | "refused_here" | "limit_reached" | "problem";

export interface ChatGptPlanAccount {
  account_id: AccountId;
  email: string | null;
  /** The one ChatGPT account in use. */
  active: boolean;
  state: ChatGptPlanState;
  /** Employees may use the plan when they work on their own. */
  background_use: boolean;
  /** Show "You're using your ChatGPT plan" once. */
  show_welcome: boolean;
  connected_at: IsoDateTime;
}

export interface ChatGptSignInDone {
  account_id: AccountId;
  /** Connected, but OpenAI did not list the models: what it said. */
  models_problem: string | null;
}

export const chatgptApi = {
  accounts: () => call<ChatGptPlanAccount[]>("chatgpt_accounts"),
  /** Opens the browser and resolves when the sign-in has ended. `page` is the browser tab's last text. */
  signIn: (accountId: AccountId | null, page: { title: string; body: string }) => call<ChatGptSignInDone>("chatgpt_sign_in", { accountId, page }),
  cancel: () => call<boolean>("chatgpt_sign_in_cancel"),
  signOut: (accountId: AccountId) => call<{ confirmed_by_openai: boolean }>("chatgpt_sign_out", { accountId }),
  setBackgroundUse: (accountId: AccountId, allowed: boolean) => call<null>("chatgpt_set_background_use", { accountId, allowed }),
  welcomeSeen: (accountId: AccountId) => call<null>("chatgpt_welcome_seen", { accountId }),
  openUsage: () => call<null>("chatgpt_open_usage"),
};

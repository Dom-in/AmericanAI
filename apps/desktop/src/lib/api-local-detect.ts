/**
 * Local model server detection (src-tauri `local_detect` over aai-app
 * local_detect.rs and aai-gateway profiles/local_detect.rs). Read-only GETs
 * to 127.0.0.1 on a fixed port list, only when the owner asks; creates
 * nothing. Same mirroring rules as `api.ts` (snake_case, `Option` as null).
 */
import { call, type AccountId, type ProviderKind } from "./api";

/** `Runtime` (serde snake_case). */
export type LocalRuntime = "ollama" | "lm_studio" | "llama_cpp" | "jan" | "vllm" | "local_ai" | "gpt4_all" | "nim";

/** `PortState` (serde tag `state`): "Outcomes shown to the user". */
export type PortState =
  | { state: "not_running" }
  | { state: "not_responding" }
  /** `tentative`: the answer fits but nothing unique proves which runtime it is. */
  | { state: "found"; runtime: LocalRuntime; tentative: boolean }
  | { state: "loading"; runtime: LocalRuntime }
  /** 401/403: a server is here and wants a key. */
  | { state: "needs_key"; likely: LocalRuntime | null }
  | { state: "open_ai_compatible" }
  | { state: "unknown" }
  | { state: "not_a_model_server" };

/** `LocalFinding`: one port's `Finding`, flattened, with the kind to add it as. */
export interface LocalFinding {
  port: number;
  /** Suggested base URL for an account the owner confirms. */
  base_url: string;
  state: PortState;
  models: string[];
  /** Loaded model count, where the runtime reports it. */
  loaded: number | null;
  /** Kind for a new account at `base_url`; `custom` for an unidentified OpenAI-compatible server; null when nothing usable answered. */
  provider: ProviderKind | null;
  /** Accounts already configured at this URL. */
  existing_account_ids: AccountId[];
}

export const localDetectApi = {
  /** Probe this computer's fixed port list. Sends only read-only GETs. */
  detect: () => call<LocalFinding[]>("local_detect"),
};

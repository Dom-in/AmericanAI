/**
 * "Get a free key": a guided flow for owners who have an account with a
 * vendor but no API key, for vendors whose keys cost nothing to create.
 *
 * Every entry is copied from a sourced doc (docs/integrations/MUST_SUPPORT.md
 * or docs/integrations/providers/*.md) and carries its source and the date it
 * was checked. Limits are always shown as "may change". A paid service is never
 * listed here.
 */
import type { IsoDate, ProviderKind } from "../provider-dashboard/types";

export type { IsoDate, ProviderKind };

export interface FreeKeyProvider {
  /** `ProviderKind` in snake_case, as the gateway names it (e.g. "gemini", "open_router"). */
  kind: ProviderKind;
  /** Vendor name shown to the owner. */
  name: string;
  /** Where the key is made (the vendor's console or its key documentation). Opened in the browser. */
  create_key_url: string;
  /** Short steps the owner follows on the vendor's site, in order. */
  steps: string[];
  /** What the free tier gives, in plain words. Shown with a "may change" label. */
  free_tier: string;
  /** What the vendor does with prompts on the free tier. */
  data_use: string;
  /** Anything that can still cost money or block the key, if the source says so. */
  caveat: string | null;
  /** The doc the facts above were copied from. */
  source_url: string;
  /** Repo doc that cites `source_url`, e.g. "docs/integrations/providers/gemini.md". */
  source_doc: string;
  /** When `source_url` was last checked, `YYYY-MM-DD`. */
  checked: IsoDate;
}

/** What the guide needs from the app. */
export interface FreeKeyGuideAdapter {
  /** Opens a URL in the owner's browser (Tauri opener in the app). */
  openExternal: (url: string) => void | Promise<void>;
  /**
   * Hands the pasted key to the Agents tab's add-account flow (a
   * provider-dashboard `NewAccount` with `api_key` set). The key is passed
   * once and must not be kept by the caller beyond that call.
   */
  onKeyReady: (provider: ProviderKind, key: string) => void | Promise<void>;
}

/** Guide steps, in order. */
export type GuideStep = "choose" | "create" | "paste" | "done";

export const GUIDE_STEPS: readonly GuideStep[] = ["choose", "create", "paste", "done"];

export interface GuideState {
  step: GuideStep;
  /** `FreeKeyProvider.kind` of the chosen vendor. */
  provider: ProviderKind | null;
  /** The owner opened the vendor's page at least once. */
  opened: boolean;
  /** The owner ticked "I have read the limits and data use". */
  acknowledged: boolean;
}

export type GuideAction =
  | { type: "choose"; provider: ProviderKind }
  | { type: "opened" }
  | { type: "acknowledge"; value: boolean }
  | { type: "next" }
  | { type: "back" }
  | { type: "saved" }
  | { type: "reset" };

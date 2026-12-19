/**
 * First-run setup: language, connect an AI, first company, optional extras, done.
 * The flow never calls the backend itself; the app passes a `FirstRunAdapter`.
 */
import type { ProviderKind } from "../provider-dashboard/types";

export type { ProviderKind };

/** Steps, in order. */
export type Step = "language" | "connect" | "company" | "extras" | "done";
export const STEPS: readonly Step[] = ["language", "connect", "company", "extras", "done"];

/** One language the app can show. `nativeName` is how speakers of it write it ("Polski"). */
export interface LocaleOption {
  /** BCP 47 code, e.g. "en", "pl", "pt-BR". */
  code: string;
  nativeName: string;
  /** English name, read to screen readers after the native one. Optional. */
  englishName?: string;
}

/**
 * Vendors whose terms let AmericanAI launch their own unmodified app with the
 * owner's own sign-in (docs/integrations/MUST_SUPPORT.md). Nothing else is offered.
 */
export type SignInVendor = "claude_code" | "antigravity";

/** Whether the vendor's own app is installed. "unknown" while checking or when the check failed. */
export type InstallState = "installed" | "missing" | "unknown";

export interface SignInStatus {
  vendor: SignInVendor;
  install: InstallState;
  /** Signed in with the owner's own account, if the app can tell. null when unknown. */
  signedIn: boolean | null;
}

export type LocalRuntime = "ollama" | "lm_studio";

export interface LocalStatus {
  runtime: LocalRuntime;
  /** The server answered on its local port. */
  running: boolean;
  /** Models it reports as downloaded; 0 when none or not running. */
  models: number;
}

/** What is connected right now, as the adapter reports it. */
export interface Connections {
  /** Saved API-key accounts. */
  apiKeys: number;
  signIn: readonly SignInStatus[];
  local: readonly LocalStatus[];
}

/** Optional extras the owner can set on the last setup step. */
export interface Extras {
  /** Discord Rich Presence. Default on, "Basic" detail (no names shared). */
  discordPresence: boolean;
  /** Check GitHub for a new signed release automatically. Installing always waits for the owner. */
  autoCheckUpdates: boolean;
}

/** What the "Done" step summarises and `finish` receives. */
export interface FirstRunResult {
  locale: string;
  /** Connected options, by kind. */
  connected: { apiKeys: number; signIn: SignInVendor[]; local: LocalRuntime[] };
  /** The owner chose to continue with nothing connected. */
  skippedAi: boolean;
  /** "wizard" when the company wizard was started, "skipped" otherwise. */
  company: "wizard" | "skipped";
  extras: Extras;
}

/** Everything the flow needs from the app. */
export interface FirstRunAdapter {
  /**
   * Languages to offer. When src/lib/i18n exists, pass its `LOCALES`.
   * Defaults to `DEFAULT_LOCALES` in strings.ts.
   */
  locales?: readonly LocaleOption[];
  /** The language in use when the flow opens. Defaults to "en". */
  currentLocale?: string;
  /** Switch the app language (i18n `setLocale`). */
  onLocale: (code: string) => void | Promise<void>;

  /** Current connections. Called on entering the Connect step and after every action there. */
  getConnections: () => Promise<Connections>;
  /** Open the app's add-API-key dialog; resolve when it closes. */
  addApiKey: () => void | Promise<void>;
  /** Save a key from the free-key guide (provider-dashboard `NewAccount` with `api_key`). Throw on failure. */
  saveApiKey: (provider: ProviderKind, key: string) => void | Promise<void>;
  /** Open a URL in the owner's browser (vendor download pages, free-key pages). */
  openExternal: (url: string) => void | Promise<void>;
  /**
   * Optional: open the vendor's own sign-in (for example a terminal running the
   * vendor's app). AmericanAI never sees the password. When absent, the card
   * only explains how to sign in.
   */
  openVendorSignIn?: (vendor: SignInVendor) => void | Promise<void>;

  /** Start the existing company wizard. The flow moves on to Extras afterwards. */
  startCompanyWizard: () => void | Promise<void>;
  /** Save the extras (Discord presence, update checks). Throw on failure. */
  saveExtras: (extras: Extras) => void | Promise<void>;
  /** Setup is finished; close the flow and mark first run done. */
  finish: (result: FirstRunResult) => void;
}

export interface FirstRunState {
  step: Step;
  locale: string;
  /** The owner ticked "Continue without an AI" on the Connect step. */
  skipAi: boolean;
  company: "wizard" | "skipped" | null;
  extras: Extras;
}

export type FirstRunAction =
  | { type: "locale"; code: string }
  | { type: "next" }
  | { type: "back" }
  | { type: "goto"; step: Step }
  | { type: "skipAi"; value: boolean }
  | { type: "company"; value: "wizard" | "skipped" }
  | { type: "extras"; patch: Partial<Extras> };

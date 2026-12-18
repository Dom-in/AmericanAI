/**
 * Every string the first-run flow shows, in plain English, ready to move into an
 * i18n namespace `firstRun` once src/lib/i18n exists. Functions take the values
 * they interpolate so translations can reorder them.
 *
 * Honesty rule: never call a paid service free. Facts about vendors come from
 * docs/integrations/MUST_SUPPORT.md (checked 2026-12-18).
 */
import type { LocaleOption, LocalRuntime, SignInVendor, Step } from "./types";

/** Used when the adapter passes no `locales`. Native names, so each owner can find their own. */
export const DEFAULT_LOCALES: readonly LocaleOption[] = [
  { code: "en", nativeName: "English", englishName: "English" },
  { code: "pl", nativeName: "Polski", englishName: "Polish" },
  { code: "sv", nativeName: "Svenska", englishName: "Swedish" },
  { code: "de", nativeName: "Deutsch", englishName: "German" },
  { code: "es", nativeName: "Español", englishName: "Spanish" },
  { code: "fr", nativeName: "Français", englishName: "French" },
  { code: "uk", nativeName: "Українська", englishName: "Ukrainian" },
  { code: "pt-BR", nativeName: "Português (Brasil)", englishName: "Portuguese (Brazil)" },
];

export const S = {
  title: "Set up AmericanAI",
  stepOf: (n: number, total: number, label: string) => `Step ${n} of ${total}: ${label}`,
  stepLabel: {
    language: "Language",
    connect: "Connect your AI",
    company: "Your first company",
    extras: "Optional extras",
    done: "Done",
  } satisfies Record<Step, string>,
  back: "Back",
  next: "Next",
  continue: "Continue",
  finish: "Finish",
  checkAgain: "Check again",
  checking: "Checking",

  // Language
  languageIntro: "Choose the language for the app. You can change it later in Settings.",
  languageGroup: "App language",
  languageFailed: (msg: string) => `Could not switch the language: ${msg}`,

  // Connect
  connectIntro: "Companies need at least one AI to do any work. Connect one or more of these. You can add more later in the Agents tab.",
  connectedCount: (n: number) => (n === 0 ? "Nothing connected yet" : n === 1 ? "1 option connected" : `${n} options connected`),
  connectFailed: (msg: string) => `Could not check connections: ${msg}`,

  apiKeyTitle: "API key",
  apiKeyBody: "Paste a key from an AI provider. Most providers charge for each use; a few offer a limited free tier.",
  apiKeyAdd: "Add an API key",
  apiKeyCount: (n: number) => (n === 0 ? "No keys saved" : n === 1 ? "1 key saved" : `${n} keys saved`),
  freeKeyLink: "Get a free key",
  freeKeyHint: "Only for providers whose keys cost nothing to create. Their free tiers have limits that can change.",
  freeKeyClose: "Close the free-key guide",

  signInTitle: "Sign in with your account",
  signInBody:
    "Use a plan you already have, through the vendor's own app. You sign in once in that app; AmericanAI never sees your password. Only vendors whose terms allow this are listed.",
  needsApp: "Needs the vendor's app",
  getApp: (name: string) => `Get ${name}`,
  openSignIn: (name: string) => `Sign in with ${name}`,
  installState: { installed: "Installed", missing: "Not installed", unknown: "Not checked yet" },
  signedIn: "Signed in",
  notSignedIn: "Not signed in yet",
  signInUnknown: "Sign-in not confirmed",

  localTitle: "Local model",
  localBody: "Run models on this computer with Ollama or LM Studio. No account needed; speed depends on your computer.",
  localRunning: (models: number) => (models === 1 ? "Running, 1 model" : `Running, ${models} models`),
  localRunningNoModels: "Running, no models downloaded",
  localMissing: "Not detected",

  skipAi: "Continue without an AI for now",
  skipAiNote: "Companies cannot do any work until an AI is connected. You can connect one later in the Agents tab.",
  needOne: "Connect at least one option, or tick \"Continue without an AI for now\".",

  // Company
  companyIntro: "A company is a team of AI employees working on your projects. The wizard helps you pick a template, a boss and the first hires.",
  companyWizard: "Start with the company wizard",
  companySkip: "Skip for now",
  companySkipNote: "You can create a company any time from the Companies page.",
  companyStarted: "Company wizard started",
  companyFailed: (msg: string) => `Could not start the company wizard: ${msg}`,

  // Extras
  extrasIntro: "These are optional. Each can be changed later in Settings.",
  discordTitle: "Discord presence",
  discordSwitch: "Show AmericanAI on my Discord profile",
  discordHint: "On by default at the Basic level: \"Running an AI company\" and how many employees are working. No names, company or task details are shared.",
  telegramTitle: "Telegram",
  telegramBody: "Get updates and approve work from your phone. Set it up later in Settings.",
  updatesTitle: "Updates",
  updatesSwitch: "Check for updates automatically",
  updatesHint: "AmericanAI checks GitHub for a new release. It only installs signed releases, and only after you click Install.",
  extrasFailed: (msg: string) => `Could not save these settings: ${msg}`,

  // Done
  doneIntro: "Setup is finished. Here is what you chose.",
  sumLanguage: "Language",
  sumAi: "AI",
  sumCompany: "Company",
  sumDiscord: "Discord presence",
  sumUpdates: "Update checks",
  sumNone: "None connected. Companies cannot work until you connect one.",
  sumWizard: "Company wizard started",
  sumSkipped: "Skipped",
  on: "On",
  off: "Off",
  onBasic: "On, Basic (no names)",
  autoCheck: "Automatic; installs only after you click",
  manualCheck: "Only when you check",
  apiKeysPart: (n: number) => (n === 1 ? "1 API key" : `${n} API keys`),
} as const;

export interface VendorInfo {
  vendor: SignInVendor;
  name: string;
  /** What plan it uses and what that costs, from MUST_SUPPORT.md. */
  plan: string;
  /** Vendor's own install page. */
  installUrl: string;
}

export const SIGN_IN_VENDORS: readonly VendorInfo[] = [
  {
    vendor: "claude_code",
    name: "Claude Code",
    plan: "Uses your paid Claude plan (Pro or Max). Anthropic's own app; AmericanAI runs it for your own work, one task at a time by default.",
    installUrl: "https://code.claude.com/docs/en/setup",
  },
  {
    vendor: "antigravity",
    name: "Antigravity",
    plan: "Google's personal plan costs nothing but has a weekly limit that can change. Google may use your interactions to improve its products; you can opt out in Antigravity's settings.",
    installUrl: "https://antigravity.google/docs/install/",
  },
];

export const LOCAL_NAMES: Record<LocalRuntime, string> = { ollama: "Ollama", lm_studio: "LM Studio" };

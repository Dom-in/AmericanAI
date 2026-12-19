/**
 * Every string the first-run flow shows. The text lives in the i18n namespace
 * `firstRun` (lib/i18n/locales/<locale>/firstRun.ts) and is read when used, so it
 * follows the app language. Functions take the values they interpolate.
 *
 * Honesty rule: never call a paid service free. Facts about vendors come from
 * docs/integrations/MUST_SUPPORT.md (checked 2026-12-18).
 */
import { t, type Params } from "@/lib/i18n";
import type { InstallState, LocaleOption, LocalRuntime, SignInVendor, Step } from "./types";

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

const k = (key: string, params?: Params) => t(`firstRun.${key}`, params);

/** Every visible string, read from the `firstRun` i18n namespace when used. */
export const S = {
  get title() { return k("title"); },
  stepOf: (n: number, total: number, label: string) => k("stepOf", { n, total, label }),
  get stepLabel(): Record<Step, string> {
    return { language: k("step.language"), connect: k("step.connect"), company: k("step.company"), extras: k("step.extras"), done: k("step.done") };
  },
  get back() { return k("back"); },
  get next() { return k("next"); },
  get continue() { return k("continue"); },
  get finish() { return k("finish"); },
  get checkAgain() { return k("checkAgain"); },
  get checking() { return k("checking"); },

  // Language
  get languageIntro() { return k("languageIntro"); },
  get languageGroup() { return k("languageGroup"); },
  languageFailed: (msg: string) => k("languageFailed", { msg }),

  // Connect
  get connectIntro() { return k("connectIntro"); },
  connectedCount: (n: number) => k("connectedCount", { count: n }),
  connectFailed: (msg: string) => k("connectFailed", { msg }),

  get apiKeyTitle() { return k("apiKeyTitle"); },
  get apiKeyBody() { return k("apiKeyBody"); },
  get apiKeyAdd() { return k("apiKeyAdd"); },
  apiKeyCount: (n: number) => k("apiKeyCount", { count: n }),
  get freeKeyLink() { return k("freeKeyLink"); },
  get freeKeyHint() { return k("freeKeyHint"); },
  get freeKeyClose() { return k("freeKeyClose"); },

  get signInTitle() { return k("signInTitle"); },
  get signInBody() { return k("signInBody"); },
  get needsApp() { return k("needsApp"); },
  getApp: (name: string) => k("getApp", { name }),
  openSignIn: (name: string) => k("openSignIn", { name }),
  get installState(): Record<InstallState, string> {
    return { installed: k("install.installed"), missing: k("install.missing"), unknown: k("install.unknown") };
  },
  get signedIn() { return k("signedIn"); },
  get notSignedIn() { return k("notSignedIn"); },
  get signInUnknown() { return k("signInUnknown"); },

  get localTitle() { return k("localTitle"); },
  get localBody() { return k("localBody"); },
  localRunning: (models: number) => k("localRunning", { count: models }),
  get localRunningNoModels() { return k("localRunningNoModels"); },
  get localMissing() { return k("localMissing"); },

  get skipAi() { return k("skipAi"); },
  get skipAiNote() { return k("skipAiNote"); },
  get needOne() { return k("needOne"); },

  // Company
  get companyIntro() { return k("companyIntro"); },
  get companyWizard() { return k("companyWizard"); },
  get companySkip() { return k("companySkip"); },
  get companySkipNote() { return k("companySkipNote"); },
  get companyStarted() { return k("companyStarted"); },
  companyFailed: (msg: string) => k("companyFailed", { msg }),

  // Extras
  get extrasIntro() { return k("extrasIntro"); },
  get discordTitle() { return k("discordTitle"); },
  get discordSwitch() { return k("discordSwitch"); },
  get discordHint() { return k("discordHint"); },
  get telegramTitle() { return k("telegramTitle"); },
  get telegramBody() { return k("telegramBody"); },
  get updatesTitle() { return k("updatesTitle"); },
  get updatesSwitch() { return k("updatesSwitch"); },
  get updatesHint() { return k("updatesHint"); },
  extrasFailed: (msg: string) => k("extrasFailed", { msg }),

  // Done
  get doneIntro() { return k("doneIntro"); },
  get sumLanguage() { return k("sumLanguage"); },
  get sumAi() { return k("sumAi"); },
  get sumCompany() { return k("sumCompany"); },
  get sumDiscord() { return k("sumDiscord"); },
  get sumUpdates() { return k("sumUpdates"); },
  get sumNone() { return k("sumNone"); },
  get sumWizard() { return k("sumWizard"); },
  get sumSkipped() { return k("sumSkipped"); },
  get on() { return k("on"); },
  get off() { return k("off"); },
  get onBasic() { return k("onBasic"); },
  get autoCheck() { return k("autoCheck"); },
  get manualCheck() { return k("manualCheck"); },
  apiKeysPart: (n: number) => k("apiKeysPart", { count: n }),
};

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
    get plan() {
      return k("plan.claude_code");
    },
    installUrl: "https://code.claude.com/docs/en/setup",
  },
  {
    vendor: "antigravity",
    name: "Antigravity",
    get plan() {
      return k("plan.antigravity");
    },
    installUrl: "https://antigravity.google/docs/install/",
  },
];

export const LOCAL_NAMES: Record<LocalRuntime, string> = { ollama: "Ollama", lm_studio: "LM Studio" };

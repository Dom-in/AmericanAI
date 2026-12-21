/**
 * The guided start: connect one AI, say what you need help with, start with one
 * employee. Types shared by its parts.
 */
import type { AccountId } from "@/lib/api";

export type Step = "connect" | "goal" | "hire";

/** The AI the first employee answers with. */
export interface Chosen {
  accountId: AccountId;
  modelId: string;
}

/** Kept between launches until the setup is finished or skipped. */
export interface Progress {
  step: Step;
  pick: Chosen | null;
  /** The owner goes on without an AI: the employee's work waits until one is connected. */
  later: boolean;
  goal: string;
  /** null: the suggestion in the app language. */
  name: string | null;
  title: string | null;
  company: string | null;
}

/** What went wrong, and the one thing that helps. */
export interface Problem {
  title: string;
  detail: string;
  fix: "retry" | "look_again" | "other_key" | "other_ai" | "more_ways";
}

/** One language the app can show. `nativeName` is how speakers of it write it ("Polski"). */
export interface LocaleOption {
  /** BCP 47 code, e.g. "en", "pl", "pt-BR". */
  code: string;
  nativeName: string;
  /** English name, read to screen readers after the native one. Optional. */
  englishName?: string;
}

/** The app's languages and how to switch (locale.ts). */
export interface LocaleAdapter {
  locales: readonly LocaleOption[];
  currentLocale: string;
  onLocale: (code: string) => Promise<void>;
}

/** Choices an older build asked for during setup; they now live in Settings (extras.ts). */
export interface Extras {
  discordPresence: boolean;
  autoCheckUpdates: boolean;
}

/** Limits mirrored from the crates' constants, shared tones and interval choices. */
import { localizeFields } from "@/lib/i18n";

/** Same strings as `Tone` in components/ui.tsx (kept here so this file has no JSX import). */
export type Tone = "neutral" | "ok" | "warn" | "danger" | "accent";

// ---- Limits (mirrors of the crates' constants) ------------------------------------

export const DEFAULT_BRANCH_PATTERN = "ai/{employee}/{task-slug}";
export const PATTERN_VARS = ["employee", "task-slug", "task-id"] as const;
export const MAX_BRANCH_LEN = 100;
export const MAX_PATTERN_LEN = 120;
export const MIN_INTERVAL_SECS = 60;
export const MAX_INTERVAL_SECS = 86_400;
export const DEFAULT_INTERVAL_SECS = 300;
export const PUSH_REMOTE = "origin";
export const PLAN_VERSION = 1;
export const MAX_STEPS = 60;
export const MAX_COMMAND_CHARS = 8000;
export const MAX_PARALLEL_BUILDS = 16;
export const MAX_DISK_GUARD_GB = 4096;
export const MIN_CI_FIX_ATTEMPTS = 1;
export const MAX_CI_FIX_ATTEMPTS = 10;
/** Prerequisites with an install recipe (`install/recipes.rs`); only these can open the install popup. */
export const INSTALLABLE_PREREQS: readonly string[] = ["rust", "dotnet-sdk-8", "node", "pwsh", "git"];

export const INTERVAL_OPTIONS: readonly { value: number; label: string }[] = [
  { value: 60, label: "Every minute" },
  { value: 300, label: "Every 5 minutes" },
  { value: 900, label: "Every 15 minutes" },
  { value: 1800, label: "Every 30 minutes" },
  { value: 3600, label: "Every hour" },
  { value: 21_600, label: "Every 6 hours" },
  { value: 86_400, label: "Once a day" },
];
for (const o of INTERVAL_OPTIONS) localizeFields(o, `repositories.interval.${o.value}`, ["label"]);

/** Connecting a repository, check-plan editing, build settings, prerequisites and view helpers. */
import type { BuildSettings, CheckPlan, CheckStep, CommitConvention, PrereqKind, PrereqReport, PrereqStatus, ProjectProfile, RepoSyncView, SourceRef, Toolchains } from "./types";
import { t } from "@/lib/i18n";
import { INSTALLABLE_PREREQS, MAX_CI_FIX_ATTEMPTS, MAX_COMMAND_CHARS, MAX_DISK_GUARD_GB, MAX_PARALLEL_BUILDS, MAX_STEPS, MIN_CI_FIX_ATTEMPTS, PLAN_VERSION } from "./repoLimits";

// ---- Connect a repository ---------------------------------------------------------------

/** Accepts `owner/name`, `https://host/owner/name(.git)` and `git@host:owner/name.git`. */
export function parseRepoInput(text: string): { owner: string; name: string } | null {
  let t = text.trim();
  if (!t) return null;
  t = t.replace(/^git@[^:]+:/, "").replace(/^[a-z]+:\/\/[^/]+\//i, "");
  t = t.replace(/\.git$/i, "").replace(/\/+$/, "");
  const parts = t.split("/");
  if (parts.length !== 2) return null;
  const [owner, name] = parts as [string, string];
  const ok = (s: string) => /^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,99})$/.test(s) && s !== "." && s !== "..";
  return ok(owner) && ok(name) ? { owner, name } : null;
}

/** A clone location under `base`, named after the repository. */
export function suggestClonePath(base: string, name: string): string {
  const b = base.trim().replace(/[\\/]+$/, "");
  if (!b || !name) return "";
  const sep = b.includes("\\") ? "\\" : "/";
  return `${b}${sep}${name}`;
}

/** A full folder path (drive, UNC or root), without `..`. `example` is shown in the message. */
export function validateFolder(path: string, example: string): string | null {
  const p = path.trim();
  if (!p) return t("repositories.folder.choose");
  if (!/^(?:[A-Za-z]:[\\/]|\\\\|\/)/.test(p)) return t("repositories.folder.fullPath", { example });
  if (p.split(/[\\/]/).includes("..")) return t("repositories.folder.noDotDot");
  return null;
}

export function validateClonePath(path: string): string | null {
  return validateFolder(path, "C:\\Code\\AmericasM");
}

// ---- Check plan editing -----------------------------------------------------------------

export function derivedFrom(s: SourceRef): string {
  return t("repositories.derivedFrom", { where: `${s.file}:${s.line}` });
}

export function moveStep(steps: readonly CheckStep[], from: number, to: number): CheckStep[] {
  if (from < 0 || from >= steps.length || to < 0 || to >= steps.length || from === to) return [...steps];
  const next = [...steps];
  const [s] = next.splice(from, 1);
  next.splice(to, 0, s!);
  return next;
}

export function updateStep(steps: readonly CheckStep[], id: string, change: Partial<CheckStep>): CheckStep[] {
  return steps.map((s) => (s.id === id ? { ...s, ...change } : s));
}

export function removeStep(steps: readonly CheckStep[], id: string): CheckStep[] {
  return steps.filter((s) => s.id !== id);
}

/** A free `check-N` id. */
export function nextStepId(steps: readonly CheckStep[]): string {
  const used = new Set(steps.map((s) => s.id));
  for (let n = steps.length + 1; ; n++) if (!used.has(`check-${n}`)) return `check-${n}`;
}

/** A new, owner-written step: disabled until the command is filled in, no sources. */
export function newStep(steps: readonly CheckStep[]): CheckStep {
  return {
    id: nextStepId(steps),
    title: t("repositories.plan.newCheck"),
    command: "",
    shell: "direct",
    env: {},
    working_directory: null,
    trigger: { when: "always" },
    kind: "other",
    enabled: false,
    needs_review: null,
    sources: [],
    test_args: [],
  };
}

function validEnvName(name: string): boolean {
  return name.length <= 128 && /^[A-Za-z_][A-Za-z0-9_]*$/.test(name);
}

function safeRelative(path: string): boolean {
  const p = path.replace(/\\/g, "/");
  return p.length > 0 && !p.startsWith("/") && !p.includes(":") && p.split("/").every((s) => s !== "..");
}

/** `CheckPlan::validate`, per step. Keys: step id, or "" for the plan. */
export function validatePlan(plan: Pick<CheckPlan, "version" | "steps">): Record<string, string> {
  const errors: Record<string, string> = {};
  if (plan.version !== PLAN_VERSION) errors[""] = t("repositories.plan.badVersion", { version: plan.version });
  if (plan.steps.length > MAX_STEPS) errors[""] = t("repositories.plan.tooMany", { max: MAX_STEPS });
  const ids = new Set<string>();
  for (const s of plan.steps) {
    const set = (m: string) => {
      if (!errors[s.id]) errors[s.id] = m;
    };
    if (!s.id.trim() || s.id.length > 64 || ids.has(s.id)) set(t("repositories.plan.badId"));
    ids.add(s.id);
    if (!s.command.trim()) set(t("repositories.plan.emptyCommand"));
    else if (s.command.length > MAX_COMMAND_CHARS) set(t("repositories.plan.longCommand", { max: MAX_COMMAND_CHARS }));
    if (s.command.includes("\0")) set(t("repositories.plan.nul"));
    for (const k of Object.keys(s.env)) if (!validEnvName(k)) set(t("repositories.plan.badEnv", { name: k }));
    if (s.working_directory !== null && !safeRelative(s.working_directory)) set(t("repositories.plan.badFolder"));
    if (s.trigger.when === "paths_changed" && s.trigger.globs.length === 0) set(t("repositories.plan.noGlobs"));
  }
  return errors;
}

export function stepsKey(steps: readonly CheckStep[]): string {
  return JSON.stringify(steps);
}

export function triggerLabel(trigger: CheckStep["trigger"]): string {
  if (trigger.when === "always") return t("repositories.trigger.always");
  if (trigger.when === "manual") return t("repositories.trigger.manual");
  return t("repositories.trigger.paths", { globs: trigger.globs.join(", ") });
}

// ---- Build settings and prerequisites ----------------------------------------------------

export type BuildField = "target_dir" | "max_parallel_builds" | "min_free_disk_gb";

/** `BuildSettings::validate`. Both numbers are `u32` in the backend, so whole numbers only. */
export function validateBuild(b: BuildSettings): Partial<Record<BuildField, string>> {
  const out: Partial<Record<BuildField, string>> = {};
  if (b.target_dir !== null && b.target_dir.trim() !== "") {
    const problem = validateFolder(b.target_dir, "D:\\Builds");
    if (problem) out.target_dir = problem;
  }
  if (!Number.isInteger(b.max_parallel_builds) || b.max_parallel_builds < 1 || b.max_parallel_builds > MAX_PARALLEL_BUILDS) {
    out.max_parallel_builds = t("repositories.between", { min: 1, max: MAX_PARALLEL_BUILDS });
  }
  if (!Number.isInteger(b.min_free_disk_gb) || b.min_free_disk_gb < 0 || b.min_free_disk_gb > MAX_DISK_GUARD_GB) {
    out.min_free_disk_gb = t("repositories.build.diskRange", { max: MAX_DISK_GUARD_GB });
  }
  return out;
}

/** The disk guard would refuse a build right now. */
export function diskGuardTripped(b: BuildSettings, freeDiskGb: number | null): boolean {
  return freeDiskGb !== null && freeDiskGb < b.min_free_disk_gb;
}

export function sameBuild(a: BuildSettings, b: BuildSettings): boolean {
  return (a.target_dir?.trim() || null) === (b.target_dir?.trim() || null) && a.max_parallel_builds === b.max_parallel_builds && a.min_free_disk_gb === b.min_free_disk_gb;
}

/** The CI-watch attempts field (`WatchSettings.max_fix_attempts`, 1 to 10). */
export function validateFixAttempts(n: number): string | null {
  return Number.isInteger(n) && n >= MIN_CI_FIX_ATTEMPTS && n <= MAX_CI_FIX_ATTEMPTS ? null : t("repositories.between", { min: MIN_CI_FIX_ATTEMPTS, max: MAX_CI_FIX_ATTEMPTS });
}

/** The backend refused a save because the record changed meanwhile (`AppError.code === "conflict"`). */
export function isConflict(error: unknown): boolean {
  return typeof error === "object" && error !== null && (error as { code?: unknown }).code === "conflict";
}

export function prereqLabel(k: PrereqKind): string {
  const v = (name: string, version: string | null) => (version ? `${name} ${version}` : name);
  switch (k.kind) {
    case "rust": {
      const extras = [...k.components, ...k.targets];
      return `${v("Rust", k.toolchain)}${extras.length ? ` (${extras.join(", ")})` : ""}`;
    }
    case "dotnet":
      return v(".NET SDK", k.version);
    case "node":
      return v("Node", k.version);
    case "python":
      return v("Python", k.version);
    case "java":
      return v("Java", k.version);
    case "go":
      return v("Go", k.version);
    case "other":
      return k.action;
  }
}

/** `PrereqReport::missing`: the tools that are not there or too old. */
export function missingPrereqs(report: PrereqReport | null): PrereqStatus[] {
  return report ? report.items.filter((i) => !i.ok) : [];
}

/** An install recipe exists, so the install popup can offer it. */
export function canInstall(p: PrereqStatus): boolean {
  return INSTALLABLE_PREREQS.includes(p.id);
}

export function missingLabel(p: PrereqStatus): string {
  if (p.found) return p.required ? t("repositories.prereq.tooOld", { name: p.name, found: p.found, required: p.required }) : t("repositories.prereq.tooOldNewer", { name: p.name, found: p.found });
  return p.required ? t("repositories.prereq.missingVersion", { name: p.name, required: p.required }) : t("repositories.prereq.missing", { name: p.name });
}

// ---- Views ------------------------------------------------------------------------------

/** The list row after a saved settings change (before the list is read again). */
export function applySettings(view: RepoSyncView, after: RepoSyncView["settings"]): RepoSyncView {
  return { ...view, settings: after, work_branch: after.work_branch ?? view.default_branch };
}

/** `Toolchains::languages`. */
export function languagesOf(t: Toolchains): string[] {
  const out: string[] = [];
  if (t.cargo) out.push("Rust");
  if (t.dotnet) out.push("C# / .NET");
  if (t.node.length > 0) out.push("JavaScript / Node");
  if (t.lua_files > 0) out.push("Lua");
  if (t.python) out.push("Python");
  if (t.powershell_scripts > 0) out.push("PowerShell");
  if (t.docker.length > 0) out.push("Docker");
  return out;
}

/** `BranchInfo::target_branch`, with where it came from. */
export function targetBranch(p: ProjectProfile): { branch: string | null; source: SourceRef | null } {
  if (p.branches.contribution_branch) return { branch: p.branches.contribution_branch.value, source: p.branches.contribution_branch.source };
  return { branch: p.branches.default_branch, source: null };
}

export function commitStyleLabel(c: CommitConvention): string {
  if (c.style === "freeform") return t("repositories.commit.none");
  const template = c.template?.value ?? t("repositories.commit.defaultTemplate");
  return t(c.scope === "expected" ? "repositories.commit.conventionalScope" : "repositories.commit.conventional", { template });
}

export function employeeName(names: ReadonlyMap<string, string>, id: string | null): string {
  if (!id) return t("repositories.employee.none");
  return names.get(id) ?? t("repositories.employee.unknown", { id: id.slice(0, 8) });
}

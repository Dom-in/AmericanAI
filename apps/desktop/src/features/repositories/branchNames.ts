/**
 * Branch-name patterns: a mirror of aai-reposync's `render_pattern` / `validate_pattern`,
 * so the preview matches what agents will really create.
 */
import { t } from "@/lib/i18n";
import { MAX_BRANCH_LEN, MAX_PATTERN_LEN, PATTERN_VARS } from "./repoLimits";

// ---- Branch names -----------------------------------------------------------------

/** `aai_git::pr::slugify`: lowercase ASCII letters and digits, single `-` between runs, at most `max` characters. */
export function slugify(s: string, max: number): string {
  let out = "";
  for (const c of s) {
    if (/^[A-Za-z0-9]$/.test(c)) out += c.toLowerCase();
    else if (!out.endsWith("-") && out.length > 0) out += "-";
    if (out.length >= max) break;
  }
  return out.replace(/-+$/, "");
}

function trimChars(s: string, chars: string, start: boolean, end: boolean): string {
  let a = 0;
  let b = s.length;
  if (start) while (a < b && chars.includes(s[a]!)) a++;
  if (end) while (b > a && chars.includes(s[b - 1]!)) b--;
  return s.slice(a, b);
}

/** `aai_git::pr::sanitize_branch`. Returns `null` when nothing usable is left. */
export function sanitizeBranch(raw: string): string | null {
  const segments: string[] = [];
  for (const seg of raw.split("/")) {
    let s = "";
    for (const c of seg) {
      if (/^[A-Za-z0-9_-]$/.test(c) || (c === "." && !s.endsWith("."))) s += c;
      else if (!s.endsWith("-")) s += "-";
    }
    s = trimChars(s, "-.", true, true);
    while (s.endsWith(".lock")) s = trimChars(s.slice(0, -".lock".length), "-.", false, true);
    if (s) segments.push(s);
  }
  const name = segments.join("/");
  if (!name || name === "HEAD") return null;
  return trimChars(name.length > 200 ? name.slice(0, 200) : name, "/-.", false, true);
}

/** A name git accepts and the backend would itself produce (`branches::is_git_safe`). */
export function isGitSafe(name: string): boolean {
  return name.length <= 255 && sanitizeBranch(name) === name;
}

export interface BranchVars {
  employee: string;
  /** A task UUID; `{task-id}` is its last 8 hex digits. */
  task_id: string;
  task_title: string;
}

/** The sample the backend validates patterns with, and the preview shows. */
export const SAMPLE_VARS: BranchVars = {
  employee: "Ada Lovelace",
  task_id: "0195d2c8-7a3b-7c4d-8e9f-0123456789ab",
  task_title: "Fix the login form",
};

function lookup(name: string, v: BranchVars): string | null {
  switch (name) {
    case "employee":
      return slugify(v.employee, 30);
    case "task-slug":
      return slugify(v.task_title, 40);
    case "task-id": {
      const hex = v.task_id.replace(/-/g, "").toLowerCase();
      return hex.slice(-8);
    }
    default:
      return null;
  }
}

export type Rendered = { ok: true; name: string } | { ok: false; error: string };

const VAR_LIST = PATTERN_VARS.map((v) => `{${v}}`).join(", ");

/** `branches::render_pattern`: substitute variables in one pass, then make the name git-safe. */
export function renderPattern(pattern: string, vars: BranchVars): Rendered {
  let out = "";
  let rest = pattern;
  for (let open = rest.indexOf("{"); open >= 0; open = rest.indexOf("{")) {
    out += rest.slice(0, open);
    const after = rest.slice(open + 1);
    const close = after.indexOf("}");
    if (close < 0) return { ok: false, error: t("repositories.pattern.notClosed") };
    const name = after.slice(0, close);
    const value = lookup(name.trim(), vars);
    if (value === null) return { ok: false, error: t("repositories.pattern.notVariable", { name: `{${name}}`, vars: VAR_LIST }) };
    out += value;
    rest = after.slice(close + 1);
  }
  if (rest.includes("}")) return { ok: false, error: t("repositories.pattern.unmatched") };
  out += rest;
  const joined = out
    .split("/")
    .filter((s) => s.length > 0)
    .join("/");
  const name = sanitizeBranch(joined);
  if (name === null) return { ok: false, error: t("repositories.pattern.unusable") };
  if (name.length > MAX_BRANCH_LEN) return { ok: true, name: trimChars(name.slice(0, MAX_BRANCH_LEN), "-/.", false, true) };
  return { ok: true, name };
}

/** `branches::validate_pattern`. Returns the problem in plain words, or `null`. */
export function validatePattern(pattern: string): string | null {
  const p = pattern.trim();
  if (p.length === 0 || p.length > MAX_PATTERN_LEN) return t("repositories.pattern.length", { max: MAX_PATTERN_LEN });
  if (!p.includes("{task-slug}") && !p.includes("{task-id}")) {
    return t("repositories.pattern.needsTask", { slug: "{task-slug}", id: "{task-id}" });
  }
  const rendered = renderPattern(p, SAMPLE_VARS);
  if (!rendered.ok) return rendered.error;
  const literal = p.split("{")[0] ?? "";
  if (literal && !rendered.name.startsWith(trimChars(literal, "-", false, true))) {
    return t("repositories.pattern.prefixUnsafe", { prefix: literal, name: rendered.name });
  }
  return null;
}

/** What the settings form shows under the pattern field. */
export function patternPreview(pattern: string): { name: string | null; error: string | null } {
  const error = validatePattern(pattern);
  if (error) return { name: null, error };
  const r = renderPattern(pattern.trim(), SAMPLE_VARS);
  return r.ok ? { name: r.name, error: null } : { name: null, error: r.error };
}

/** A work branch name the backend accepts (no glob characters). */
export function validateWorkBranch(name: string): string | null {
  const n = name.trim();
  if (!n) return t("repositories.workBranch.choose");
  if (/[*?[]/.test(n)) return t("repositories.workBranch.isPattern", { name: n });
  if (!isGitSafe(n)) return t("repositories.workBranch.unsafe", { name: n });
  return null;
}

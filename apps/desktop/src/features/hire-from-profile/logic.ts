/**
 * Pure logic for hiring from a job profile: ordering and search of profiles,
 * model choice, hire readiness, the stated purpose for analysis jobs, and the
 * profile editor's validation (a mirror of `aai_jobs::validate_spec`).
 * No React, no adapter calls.
 */
import { formatDate, formatUsd } from "@/lib/format";
import { localizeFields, plural, t, tr } from "@/lib/i18n";
import { modelReason } from "@/lib/modelReasons";
import {
  KNOWN_TOOLS,
  LIMITS,
  RE_TOOLS,
  type AnalysisPurpose,
  type ApprovalPolicy,
  type CheckCost,
  type EligibleModel,
  type HireOrg,
  type HireOutcome,
  type HireRequest,
  type JobProfile,
  type JobSpec,
  type ManagerOption,
  type MinTier,
  type ModelRef,
  type ModelTier,
  type Skill,
  type StatedPurpose,
  type SuggestedHire,
  type SuggestionSource,
  type ToolCheckRun,
} from "./types";

// ---- Labels ---------------------------------------------------------------------

export const TIER_LABEL: Record<ModelTier, string> = {
  frontier: "Frontier",
  strong: "Strong",
  standard: "Standard",
  light: "Light",
  unrated: "Unrated",
};
localizeFields(TIER_LABEL, "hireFromProfile.tier", Object.keys(TIER_LABEL) as (keyof typeof TIER_LABEL)[]);

export const APPROVAL_LABEL: Record<ApprovalPolicy, string> = {
  always_ask: "Always ask",
  ask_for_high_risk: "Ask for high risk",
  allow_within_limits: "Allow within limits",
};
localizeFields(APPROVAL_LABEL, "hireFromProfile.approval", Object.keys(APPROVAL_LABEL) as (keyof typeof APPROVAL_LABEL)[]);

export const PURPOSE_LABEL: Record<AnalysisPurpose, string> = {
  interoperability: "Interoperability",
  security_research: "Security research",
  debugging: "Debugging",
  compatibility: "Compatibility",
};
localizeFields(PURPOSE_LABEL, "hireFromProfile.purpose", Object.keys(PURPOSE_LABEL) as (keyof typeof PURPOSE_LABEL)[]);

export const SOURCE_LABEL: Record<SuggestionSource, string> = {
  ceo: "CEO",
  assistant: "Assistant",
  planner: "Planner",
  manager: "Manager",
};
localizeFields(SOURCE_LABEL, "hireFromProfile.source", Object.keys(SOURCE_LABEL) as (keyof typeof SOURCE_LABEL)[]);

/** One-line description of each known tool, for pickers and previews. */
export const TOOL_LABEL: Record<string, string> = {
  "fs.read": "Read workspace files",
  "fs.write": "Write workspace files",
  "code.search": "Search code",
  "shell.run": "Run shell commands",
  git: "Use git",
  "build.run": "Run builds",
  "tests.run": "Run tests",
  "web.search": "Search the web",
  "web.fetch": "Fetch web pages",
  browser: "Drive a browser",
  "docs.write": "Write documents",
  "data.analyze": "Analyse data",
  "image.generate": "Generate images",
  "security.scan": "Security scans",
  "db.query": "Query databases",
  deploy: "Deploy",
  "task.manage": "Manage tasks",
  "message.send": "Send messages",
  "research.notebook": "Keep a research notebook",
  "re.analyze": "Static reverse engineering (every re.* tool)",
  "re.identify": "File type, size and hashes",
  "re.headers": "Structure, sections, imports and exports",
  "re.strings": "Printable strings and indicators",
  "re.hexdump": "Hex view of a byte range",
  "re.entropy": "Packed, compressed or encrypted regions",
  "re.diff": "Differences between two versions of a file",
  "re.archive_list": "Archive contents, without extracting",
  "re.tools_detect": "Which external analysers are installed",
};
localizeFields(TOOL_LABEL, "hireFromProfile.tool", Object.keys(TOOL_LABEL));

export function toolLabel(id: string): string {
  return TOOL_LABEL[id] ?? id;
}

// ---- Tiers ------------------------------------------------------------------------

const RANK: Record<ModelTier, number> = { frontier: 4, strong: 3, standard: 2, light: 1, unrated: 0 };

/** Same rule as `aai_staffing::Tier::at_least` for a job minimum: an unrated model meets none. */
export function tierAtLeast(have: ModelTier, min: MinTier): boolean {
  return have !== "unrated" && RANK[have] >= RANK[min];
}

// ---- Profiles ------------------------------------------------------------------------

export const RESEARCHER_ID = "builtin:researcher";
export const REVERSE_ENGINEER_ID = "builtin:reverse_engineer";

/** A Reverse Engineer, a clone of one, or any profile that uses the static reverse-engineering tools. */
export function isReverseEngineer(profile: Pick<JobProfile, "id" | "cloned_from" | "spec">): boolean {
  return profile.id === REVERSE_ENGINEER_ID || profile.cloned_from === REVERSE_ENGINEER_ID || profile.spec.tools.some((t) => RE_TOOLS.includes(t));
}

/** The rules shown prominently for a Reverse Engineer, before anything else. */
export const REVERSE_ENGINEER_RULES: readonly { title: string; detail: string }[] = [
  { title: "Only files you have the right to analyse", detail: "It works only on files you place in the company workspace and are entitled to analyse. It never downloads or obtains other binaries." },
  { title: "Static analysis only", detail: "It never runs, loads, installs or emulates a file under analysis: identification, hashes, headers, strings, hex views and disassembly only." },
  { title: "No DRM or licence-check bypass", detail: "No cracking, key generators, activation or copy-protection bypass, and no extraction of passwords, keys or sign-in details." },
];
REVERSE_ENGINEER_RULES.forEach((r, i) => localizeFields(r as unknown as Record<string, unknown>, `hireFromProfile.rule${i}`, ["title", "detail"]));

export function canEdit(profile: JobProfile): boolean {
  return profile.origin === "custom";
}

/** Researcher and Reverse Engineer first, then other built-ins in their order, then custom profiles by title. */
export function orderProfiles(profiles: readonly JobProfile[]): JobProfile[] {
  const first = [RESEARCHER_ID, REVERSE_ENGINEER_ID];
  const pinned = first.map((id) => profiles.find((p) => p.id === id)).filter((p): p is JobProfile => !!p);
  const builtins = profiles.filter((p) => p.origin === "built_in" && !first.includes(p.id));
  const custom = profiles.filter((p) => p.origin === "custom").sort((a, b) => a.spec.title.localeCompare(b.spec.title));
  return [...pinned, ...builtins, ...custom];
}

/** Lower-case words; anything but letters, digits, `+` and `#` separates (as `normalize_skill_name`). */
export function normalizeName(text: string): string {
  return text
    .toLowerCase()
    .replace(/[^\p{L}\p{N}+#]+/gu, " ")
    .trim()
    .replace(/\s+/g, " ");
}

/** Every word of `query` must appear (as a prefix of a word) in the profile's title, summary, skills, tools or keywords. */
export function searchProfiles(profiles: readonly JobProfile[], query: string): JobProfile[] {
  const words = normalizeName(query).split(" ").filter(Boolean);
  if (words.length === 0) return [...profiles];
  return profiles.filter((p) => {
    const s = p.spec;
    const hay = normalizeName([s.title, s.summary, ...s.skills.map((k) => k.name), ...s.tools, ...s.keywords.map((k) => k.replace(/\*/g, ""))].join(" "))
      .split(" ")
      .filter(Boolean);
    return words.every((w) => hay.some((h) => h.startsWith(w)));
  });
}

/** The strongest skills first, at most `n`. */
export function keySkills(spec: JobSpec, n = 4): Skill[] {
  return [...spec.skills].sort((a, b) => b.level - a.level).slice(0, n);
}

// ---- Models ------------------------------------------------------------------------------

export interface ModelChoice {
  model: EligibleModel;
  selectable: boolean;
  /** Selectable although nobody has rated it; `reason` says so. */
  unrated: boolean;
  /** Selectable although only advice is against it (a level below the job's, no tool support, no image input); `reason` says what may not work. */
  warned: boolean;
  /** The person can have its tool use checked: never checked, or checked and failed. */
  check: "unknown" | "failed" | null;
  reason: string | null;
}

/**
 * Whether the owner may pick `model` for a hire from `spec`. The backend's
 * verdict decides; the profile's minimum tier and vision need are checked
 * here too, so a weaker model is never offered without a warning.
 *
 * A model nobody has rated is never "eligible", but the person hiring may
 * choose it when that is the only thing against it, told so in `reason`.
 * The same holds for any model only advice is against (`warning_choice`):
 * it is the owner's choice, with a plain warning of what may not work. Only
 * what cannot work (a connection that is not ready) stays switched off.
 */
export function modelChoice(model: EligibleModel, spec: Pick<JobSpec, "min_tier" | "needs_vision">): ModelChoice {
  const visionMissing = spec.needs_vision && !model.vision;
  const warning = model.warning_choice === true;
  if (!model.eligible && model.unrated_choice && model.tier === "unrated" && !visionMissing) return { model, selectable: true, unrated: true, warned: false, check: null, reason: t("hireFromProfile.notRatedYet") };
  if (!model.eligible && model.can_check_tools) {
    if (warning) {
      return model.tools_tested
        ? { model, selectable: true, unrated: false, warned: true, check: "failed", reason: t("ownerChoice.toolsFailed", { date: formatDate(model.tools_tested.at) }) }
        : { model, selectable: true, unrated: false, warned: true, check: "unknown", reason: t("ownerChoice.toolsUnknown") };
    }
    return model.tools_tested
      ? { model, selectable: false, unrated: false, warned: false, check: "failed", reason: t("hireFromProfile.toolsFailed", { date: formatDate(model.tools_tested.at) }) }
      : { model, selectable: false, unrated: false, warned: false, check: "unknown", reason: t("hireFromProfile.toolsUnknown") };
  }
  const said = model.reason ? modelReason(model.reason) : t("hireFromProfile.notEligible");
  if (!model.eligible && warning) return { model, selectable: true, unrated: false, warned: true, check: null, reason: said };
  // The backend's refusal is the explanation; the local checks only warn about what it let through.
  if (!model.eligible) return { model, selectable: false, unrated: false, warned: false, check: null, reason: said };
  const reasons: string[] = [];
  if (!tierAtLeast(model.tier, spec.min_tier)) {
    reasons.push(
      model.tier === "unrated"
        ? t("hireFromProfile.needsTierUnrated", { tier: TIER_LABEL[spec.min_tier], model: model.display_name })
        : t("hireFromProfile.needsTier", { tier: TIER_LABEL[spec.min_tier], model: model.display_name, have: TIER_LABEL[model.tier] }),
    );
  }
  if (visionMissing) reasons.push(t("hireFromProfile.needsVision"));
  return { model, selectable: true, unrated: false, warned: reasons.length > 0, check: null, reason: reasons.length ? reasons.join(" ") : null };
}

/** Models that fit first, then those with a warning, then those switched off; within each by tier (strongest first), then by name. */
export function modelChoices(models: readonly EligibleModel[], spec: Pick<JobSpec, "min_tier" | "needs_vision">): ModelChoice[] {
  const fit = (c: ModelChoice) => (!c.selectable ? 0 : c.warned ? 1 : 2);
  return models
    .map((m) => modelChoice(m, spec))
    .sort((a, b) => fit(b) - fit(a) || RANK[b.model.tier] - RANK[a.model.tier] || a.model.display_name.localeCompare(b.model.display_name));
}

/** A model on its connection, without the rest of the option. */
export function refOf(m: ModelRef): ModelRef {
  return { provider: m.provider, model_id: m.model_id, account_id: m.account_id };
}

/** What one tool check costs, said before the click: the backend's estimate, or one request of a plan. */
export function checkCostText(cost: CheckCost | null | undefined): string {
  switch (cost?.kind) {
    case "usd":
      return t("hireFromProfile.toolsCostUsd", { amount: formatUsd(cost.at_most) });
    case "plan":
      return t("hireFromProfile.toolsCostPlan");
    case "free":
      return t("hireFromProfile.toolsCostFree");
    default:
      return t("hireFromProfile.toolsCostUnknown");
  }
}

/** Why a check told us nothing, and whether it may have cost something. */
export function notCheckedText(run: Extract<ToolCheckRun, { status: "not_checked" }>): string {
  const why = t(`hireByDescribing.skip.${run.why}`);
  return [why, ...(run.request_sent ? [t("hireByDescribing.requestSent")] : []), t("hireFromProfile.toolsStillUnknown")].join(" ");
}

/** One key per model per account, e.g. "anthropic/big@acc-1". */
export function modelKey(m: ModelRef): string {
  return `${m.provider}/${m.model_id}@${m.account_id}`;
}

/**
 * The first of `preferred` (model ids or `provider/model` keys) that is selectable, else the only
 * connected model if it is selectable, else null. A model with a warning is never chosen for the
 * owner: they pick it themselves, having read the warning.
 */
export function initialModel(choices: readonly ModelChoice[], preferred: readonly string[]): ModelRef | null {
  const pickable = (c: ModelChoice | undefined) => c?.selectable === true && !c.warned;
  for (const p of preferred) {
    const hit = choices.find((c) => pickable(c) && (`${c.model.provider}/${c.model.model_id}` === p || c.model.model_id === p));
    if (hit) return refOf(hit.model);
  }
  const only = choices.length === 1 ? choices[0] : undefined;
  return only && pickable(only) ? refOf(only.model) : null;
}

// ---- Org --------------------------------------------------------------------------------

/** Managers who can lead a hire in `departmentId`: company-wide bosses and that department's managers. */
export function managersFor(org: HireOrg, departmentId: string | null): ManagerOption[] {
  return org.managers.filter((m) => m.department_id === null || (departmentId !== null && m.department_id === departmentId));
}

// ---- Stated purpose (Reverse Engineer, Security Auditor) ----------------------------------

/** `aai_jobs::authorisation::REFUSED_AIMS`. */
const REFUSED_AIMS: readonly [string, string][] = [
  ["crack", "crack"],
  ["keygen", "keygen"],
  ["drm", "drm"],
  ["bypass", "bypass"],
  ["licence check", "licence"],
  ["license check", "licence"],
  ["extract password", "credentials"],
  ["extract credential", "credentials"],
  ["dump password", "credentials"],
  ["dump credential", "credentials"],
  ["piracy", "piracy"],
];

/** The refused aim a statement asks for, if any. */
export function refusedAim(statement: string): string | null {
  const lower = statement.toLowerCase();
  const id = REFUSED_AIMS.find(([w]) => lower.includes(w))?.[1];
  return id ? t(`hireFromProfile.aim.${id}`) : null;
}

export interface PurposeDraft {
  purpose: AnalysisPurpose | null;
  statement: string;
  rights_confirmed: boolean;
}

export const EMPTY_PURPOSE: PurposeDraft = { purpose: null, statement: "", rights_confirmed: false };

/** Problems with a stated purpose, in the order the form shows its fields. Empty when it can be sent. */
export function purposeProblems(p: PurposeDraft): string[] {
  const out: string[] = [];
  if (!p.purpose) out.push(t("hireFromProfile.choosePurpose"));
  const statement = p.statement.trim();
  const len = [...statement].length;
  if (len < LIMITS.statementMin || len > LIMITS.statementMax) out.push(t("hireFromProfile.describePurpose", { min: LIMITS.statementMin, max: LIMITS.statementMax }));
  const aim = refusedAim(statement);
  if (aim) out.push(t("hireFromProfile.aimRefused", { aim }));
  if (!p.rights_confirmed) out.push(t("hireFromProfile.confirmRights"));
  return out;
}

export function toStatedPurpose(p: PurposeDraft): StatedPurpose | null {
  if (!p.purpose || purposeProblems(p).length > 0) return null;
  return { purpose: p.purpose, statement: p.statement.trim(), rights_confirmed: true };
}

// ---- Hire readiness ------------------------------------------------------------------------

export interface HireDraft {
  name: string;
  department_id: string | null;
  manager_id: string | null;
  model: ModelRef | null;
  purpose: PurposeDraft;
}

export function nameProblem(name: string): string | null {
  return [...name.trim()].length > LIMITS.title ? t("hireFromProfile.nameTooLong", { max: LIMITS.title }) : null;
}

/** Why the hire cannot be confirmed yet. Empty when it can. */
export function hireProblems(draft: HireDraft, profile: JobProfile, choices: readonly ModelChoice[], org: HireOrg): string[] {
  const out: string[] = [];
  const n = nameProblem(draft.name);
  if (n) out.push(n);
  if (draft.department_id !== null && !org.departments.some((d) => d.id === draft.department_id)) out.push(t("hireFromProfile.chooseDepartment"));
  if (draft.manager_id !== null && !managersFor(org, draft.department_id).some((m) => m.id === draft.manager_id)) out.push(t("hireFromProfile.chooseManager"));
  const model = draft.model;
  if (!model) out.push(t("hireFromProfile.chooseModel"));
  else {
    const c = choices.find((x) => modelKey(x.model) === modelKey(model));
    if (!c) out.push(t("hireFromProfile.modelGone"));
    else if (!c.selectable) out.push(c.reason ?? t("hireFromProfile.modelNotEligible"));
  }
  if (profile.spec.requires_authorisation) out.push(...purposeProblems(draft.purpose));
  return out;
}

// ---- Hire dialog steps --------------------------------------------------------

export type HireStep = "profile" | "details" | "confirm";

/** The dialog's steps in order, with the heading each one shows and its primary action. */
export const HIRE_STEPS: readonly { id: HireStep; title: string; action: string }[] = [
  { id: "profile", title: "Choose a job", action: "Continue" },
  { id: "details", title: "Name, place and model", action: "Review" },
  { id: "confirm", title: "Review and confirm", action: "Hire" },
];
for (const st of HIRE_STEPS) localizeFields(st as unknown as Record<string, unknown>, `hireFromProfile.step.${st.id}`, ["title", "action"]);

/** 1-based position of a step, for "Step N of 3". */
export function stepNumber(step: HireStep): number {
  return HIRE_STEPS.findIndex((s) => s.id === step) + 1;
}

/** Spoken when the step changes; focus moves to the step's heading at the same time. */
export function stepAnnouncement(step: HireStep): string {
  const s = HIRE_STEPS[stepNumber(step) - 1];
  return t("hireFromProfile.stepOf", { n: stepNumber(step), total: HIRE_STEPS.length, title: s?.title ?? "" });
}

/** Spoken once when a confirm or save attempt is refused; the list itself stays as static text. */
export function problemsAnnouncement(problems: readonly string[], action: string): string {
  if (problems.length === 0) return "";
  return plural("hireFromProfile.fixProblems", problems.length, { action: tr(`hireFromProfile.verb.${action}`, action), problems: problems.join(" ") });
}

/** `chosen` is the option behind `draft.model`, as the owner saw it: its "not rated yet" is what they accept. */
export function buildHireRequest(draft: HireDraft, profile: JobProfile, org: HireOrg, chosen: ModelChoice | null): HireRequest | null {
  if (!draft.model) return null;
  const name = draft.name.trim();
  return {
    profile_id: profile.id,
    profile_version: profile.version,
    company_id: org.company_id,
    department_id: draft.department_id,
    manager_id: draft.manager_id,
    name: name === "" ? null : name,
    model: draft.model,
    stated_purpose: profile.spec.requires_authorisation ? toStatedPurpose(draft.purpose) : null,
    accept_unrated: chosen?.unrated ?? false,
    accept_warnings: chosen?.warned ?? false,
  };
}

export function outcomeText(outcome: HireOutcome): { tone: "ok" | "warn" | "danger"; title: string; detail: string | null } {
  switch (outcome.status) {
    case "hired":
      return {
        tone: "ok",
        title: t("hireFromProfile.hired", { name: outcome.employee_name }),
        detail: outcome.tools_withheld.length ? t("hireFromProfile.withheld", { tools: outcome.tools_withheld.map(toolLabel).join(", ") }) : null,
      };
    case "use_existing":
      return { tone: "warn", title: t("hireFromProfile.alreadyCovers", { name: outcome.employee_name }), detail: outcome.reason };
    case "needs_approval":
      return { tone: "warn", title: t("hireFromProfile.waitingApproval"), detail: outcome.reason };
    case "denied":
      return { tone: "danger", title: t("hireFromProfile.refused"), detail: outcome.reason };
  }
}

// ---- Suggested hires ------------------------------------------------------------------------

/** Pending suggestions, newest first. */
export function pendingSuggestions(list: readonly SuggestedHire[]): SuggestedHire[] {
  return list.filter((s) => s.status === "pending").sort((a, b) => b.created_at.localeCompare(a.created_at));
}

// ---- Profile editor -----------------------------------------------------------------------

/** The editor's form: list fields as text, one item per line. */
export interface SpecDraft {
  title: string;
  summary: string;
  duties: string;
  /** One skill per line: "Name: level". */
  skills: string;
  tools: string[];
  approval_policy: ApprovalPolicy;
  min_tier: MinTier;
  needs_vision: boolean;
  instructions: string;
  deliverable: string;
  /** Comma- or line-separated. */
  keywords: string;
  requires_authorisation: boolean;
}

export type SpecField = "title" | "summary" | "duties" | "skills" | "tools" | "instructions" | "deliverable" | "keywords";
export type SpecErrors = Partial<Record<SpecField, string>>;

export function emptyDraft(): SpecDraft {
  return {
    title: "",
    summary: "",
    duties: "",
    skills: "",
    tools: [],
    approval_policy: "ask_for_high_risk",
    min_tier: "standard",
    needs_vision: false,
    instructions: "",
    deliverable: "",
    keywords: "",
    requires_authorisation: false,
  };
}

export function specToDraft(spec: JobSpec): SpecDraft {
  return {
    title: spec.title,
    summary: spec.summary,
    duties: spec.duties.join("\n"),
    skills: spec.skills.map((s) => `${s.name}: ${s.level}`).join("\n"),
    tools: [...spec.tools],
    approval_policy: spec.approval_policy,
    min_tier: spec.min_tier,
    needs_vision: spec.needs_vision,
    instructions: spec.instructions,
    deliverable: spec.deliverable,
    keywords: spec.keywords.join(", "),
    requires_authorisation: spec.requires_authorisation,
  };
}

const lines = (text: string) =>
  text
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);

/** "Name: 4" per line. */
export function parseSkills(text: string): { skills: Skill[]; error: string | null } {
  const skills: Skill[] = [];
  for (const line of lines(text)) {
    const m = /^(.*?)\s*[:\-–]\s*(\d+)$/.exec(line);
    if (!m || !m[1]) return { skills, error: t("hireFromProfile.skillFormat", { line }) };
    skills.push({ name: m[1].trim(), level: Number(m[2]) });
  }
  return { skills, error: null };
}

export function parseKeywords(text: string): string[] {
  return text
    .split(/[,\n]/)
    .map((k) => k.trim())
    .filter(Boolean);
}

/** Canonical keyword (`aai_jobs::profile::keyword`), or an error message. */
function keyword(raw: string): { ok: true; value: string } | { ok: false; error: string } {
  const k = raw.split(/\s+/).filter(Boolean).join(" ").toLowerCase();
  for (const word of k.split(" ")) {
    const stem = word.endsWith("*") ? word.slice(0, -1) : word;
    if (stem === "" || !/^[\p{L}\p{N}+#]+$/u.test(stem)) return { ok: false, error: t("hireFromProfile.keywordChars", { raw }) };
    if (word.endsWith("*") && [...stem].length < 3) return { ok: false, error: t("hireFromProfile.keywordStar", { raw }) };
  }
  return { ok: true, value: k };
}

export function unknownTools(tools: readonly string[]): string[] {
  return tools.filter((t) => !KNOWN_TOOLS.includes(t));
}

/** Trim, drop blanks, sort and de-duplicate (`aai_org::tools::normalize`). */
export function normalizeTools(tools: readonly string[]): string[] {
  return [...new Set(tools.map((t) => t.trim()).filter(Boolean))].sort();
}

function textProblem(label: string, value: string, max: number): string | null {
  const v = value.trim();
  if (!v) return t("hireFromProfile.fieldEmpty", { label });
  if ([...v].length > max) return t("hireFromProfile.fieldTooLong", { label, max });
  return null;
}

/**
 * Validate a draft the way `aai_jobs::validate_spec` does: blank or over-long
 * text, duties and skills counts, skill levels 1 to 5, duplicate skills,
 * malformed keywords and unknown tool ids (with the list of known ones).
 * The backend checks again; this only lets the form say so early.
 */
export function validateDraft(d: SpecDraft): { ok: true; spec: JobSpec } | { ok: false; errors: SpecErrors } {
  const errors: SpecErrors = {};
  const ti = textProblem(t("hireFromProfile.field.title"), d.title, LIMITS.title);
  if (ti) errors.title = ti;
  const s = textProblem(t("hireFromProfile.field.summary"), d.summary, LIMITS.summary);
  if (s) errors.summary = s;
  const ins = textProblem(t("hireFromProfile.field.instructions"), d.instructions, LIMITS.instructions);
  if (ins) errors.instructions = ins;
  const del = textProblem(t("hireFromProfile.field.deliverable"), d.deliverable, LIMITS.deliverable);
  if (del) errors.deliverable = del;

  const duties = lines(d.duties);
  if (duties.length === 0) errors.duties = t("hireFromProfile.needDuty");
  else if (duties.length > LIMITS.duties) errors.duties = t("hireFromProfile.tooManyDuties", { max: LIMITS.duties, got: duties.length });
  else if (duties.some((l) => [...l].length > LIMITS.line)) errors.duties = t("hireFromProfile.dutyTooLong", { max: LIMITS.line });

  const parsed = parseSkills(d.skills);
  if (parsed.error) errors.skills = parsed.error;
  else if (parsed.skills.length === 0 || parsed.skills.length > LIMITS.skills) errors.skills = t("hireFromProfile.skillCount", { max: LIMITS.skills, got: parsed.skills.length });
  else {
    const seen = new Set<string>();
    for (const k of parsed.skills) {
      if ([...k.name].length > LIMITS.title) {
        errors.skills = t("hireFromProfile.skillTooLong", { name: k.name, max: LIMITS.title });
        break;
      }
      if (!Number.isInteger(k.level) || k.level < 1 || k.level > 5) {
        errors.skills = t("hireFromProfile.skillLevel", { name: k.name, level: String(k.level) });
        break;
      }
      const key = normalizeName(k.name);
      if (seen.has(key)) {
        errors.skills = t("hireFromProfile.skillDuplicate", { name: k.name });
        break;
      }
      seen.add(key);
    }
  }

  const tools = normalizeTools(d.tools);
  const unknown = unknownTools(tools);
  if (unknown.length) errors.tools = t("hireFromProfile.unknownToolIds", { ids: unknown.join(", "), known: KNOWN_TOOLS.join(", ") });

  const keywords: string[] = [];
  for (const raw of parseKeywords(d.keywords)) {
    const k = keyword(raw);
    if (!k.ok) {
      errors.keywords = k.error;
      break;
    }
    if (!keywords.includes(k.value)) keywords.push(k.value);
  }
  if (!errors.keywords && keywords.length > LIMITS.keywords) errors.keywords = t("hireFromProfile.tooManyKeywords", { max: LIMITS.keywords, got: keywords.length });

  if (Object.keys(errors).length > 0) return { ok: false, errors };
  return {
    ok: true,
    spec: {
      title: d.title.trim(),
      summary: d.summary.trim(),
      duties,
      skills: parsed.skills.map((k) => ({ name: k.name.trim(), level: k.level })),
      tools,
      approval_policy: d.approval_policy,
      min_tier: d.min_tier,
      needs_vision: d.needs_vision,
      instructions: d.instructions.trim(),
      deliverable: d.deliverable.trim(),
      keywords,
      requires_authorisation: d.requires_authorisation,
    },
  };
}

/** A title not yet used (titles are unique, compared as `title_key`): "Copy of X", "Copy of X (2)" ... */
export function cloneTitle(title: string, existing: readonly string[]): string {
  const taken = new Set(existing.map(normalizeName));
  const base = t("hireFromProfile.copyOf", { title }).slice(0, LIMITS.title);
  if (!taken.has(normalizeName(base))) return base;
  for (let n = 2; ; n++) {
    const candidate = `${base.slice(0, LIMITS.title - 5)} (${n})`;
    if (!taken.has(normalizeName(candidate))) return candidate;
  }
}

/** Another profile already has this title. */
export function titleTaken(title: string, profiles: readonly JobProfile[], exceptId: string | null): boolean {
  const key = normalizeName(title);
  return key !== "" && profiles.some((p) => p.id !== exceptId && normalizeName(p.spec.title) === key);
}

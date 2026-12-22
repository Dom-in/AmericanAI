import { describe, expect, it } from "vitest";
import { CUSTOM, MODELS, ORG, PROFILES, QA, RESEARCHER, REVERSE_ENGINEER, SUGGESTION } from "./fixtures.test-data";
import { KNOWN_TOOLS, RE_TOOL_IDS } from "./types";
import {
  EMPTY_PURPOSE,
  HIRE_STEPS,
  problemsAnnouncement,
  stepAnnouncement,
  stepNumber,
  buildHireRequest,
  cloneTitle,
  emptyDraft,
  hireProblems,
  initialModel,
  isReverseEngineer,
  managersFor,
  modelChoice,
  modelChoices,
  checkCostText,
  notCheckedText,
  orderProfiles,
  outcomeText,
  parseSkills,
  pendingSuggestions,
  purposeProblems,
  refusedAim,
  searchProfiles,
  specToDraft,
  tierAtLeast,
  titleTaken,
  validateDraft,
  type HireDraft,
  type PurposeDraft,
  type SpecDraft,
} from "./logic";

const GOOD_PURPOSE: PurposeDraft = { purpose: "interoperability", statement: "Our own save-file format, to write a converter.", rights_confirmed: true };

describe("hire dialog steps", () => {
  it("numbers the three steps in order", () => {
    expect(HIRE_STEPS.map((s) => s.id)).toEqual(["profile", "details", "confirm"]);
    expect(["profile", "details", "confirm"].map((s) => stepNumber(s as "profile"))).toEqual([1, 2, 3]);
  });

  it("announces the step's position and heading", () => {
    expect(stepAnnouncement("details")).toBe("Step 2 of 3: Name, place and model");
    expect(stepAnnouncement("confirm")).toBe("Step 3 of 3: Review and confirm");
  });

  it("announces refused attempts once, with a count and every problem", () => {
    expect(problemsAnnouncement([], "hire")).toBe("");
    expect(problemsAnnouncement(["Choose a model."], "hire")).toBe("Fix 1 problem before you hire: Choose a model.");
    expect(problemsAnnouncement(["Keep the title short.", "Add a duty."], "save")).toBe("Fix 2 problems before you save: Keep the title short. Add a duty.");
  });
});

describe("profiles", () => {
  it("lists Researcher and Reverse Engineer first, then built-ins, then custom by title", () => {
    expect(orderProfiles(PROFILES).map((p) => p.id)).toEqual(["builtin:researcher", "builtin:reverse_engineer", "builtin:qa_tester", "custom:1"]);
  });

  it("searches title, skills, tools and keywords by word prefix; every word must match", () => {
    expect(searchProfiles(PROFILES, "disas").map((p) => p.id)).toEqual(["builtin:reverse_engineer"]);
    expect(searchProfiles(PROFILES, "re.analyze").map((p) => p.id)).toEqual(["builtin:reverse_engineer"]);
    expect(searchProfiles(PROFILES, "decompil").map((p) => p.id)).toEqual(["builtin:reverse_engineer"]);
    expect(searchProfiles(PROFILES, "research archive").map((p) => p.id)).toEqual(["custom:1"]);
    expect(searchProfiles(PROFILES, "  ")).toHaveLength(4);
    expect(searchProfiles(PROFILES, "zzz")).toEqual([]);
  });

  it("recognises a Reverse Engineer by id, by clone or by its tools", () => {
    expect(isReverseEngineer(REVERSE_ENGINEER)).toBe(true);
    expect(isReverseEngineer({ ...CUSTOM, cloned_from: "builtin:reverse_engineer" })).toBe(true);
    expect(isReverseEngineer({ ...CUSTOM, spec: { ...CUSTOM.spec, tools: ["re.analyze"] } })).toBe(true);
    expect(isReverseEngineer(RESEARCHER)).toBe(false);
  });
});

describe("models", () => {
  it("compares tiers like aai-staffing; unrated meets no minimum", () => {
    expect(tierAtLeast("frontier", "strong")).toBe(true);
    expect(tierAtLeast("standard", "strong")).toBe(false);
    expect(tierAtLeast("unrated", "light")).toBe(false);
  });

  it("keeps the backend's reason and adds the profile's own checks", () => {
    const [small, big, tiny] = MODELS;
    expect(modelChoice(small!, REVERSE_ENGINEER.spec).selectable).toBe(false);
    expect(modelChoice(small!, REVERSE_ENGINEER.spec).reason).toContain("A Reverse Engineer needs a Frontier model");
    expect(modelChoice(big!, REVERSE_ENGINEER.spec)).toMatchObject({ selectable: true, reason: null });
    // The backend said eligible, but the model is unrated: the owner may still take it, warned.
    expect(modelChoice(tiny!, REVERSE_ENGINEER.spec)).toMatchObject({ selectable: true, warned: true, reason: "This job needs a Frontier model or better; Tiny is not rated yet." });
    expect(modelChoice({ ...big!, vision: false }, { min_tier: "light", needs_vision: true }).reason).toBe("This job needs a model that accepts images.");
  });

  it("lets the person choose an unrated model when only the rating is missing, and says so", () => {
    const tiny = { ...MODELS[2]!, eligible: false, unrated_choice: true, reason: "this job needs a strong model or better; this one is unrated" };
    const c = modelChoice(tiny, QA.spec);
    expect(c).toMatchObject({ selectable: true, unrated: true, reason: "Not rated yet, so we can't say how good it is for this job." });
    // Anything else against it, or a rating that is too low, still refuses.
    expect(modelChoice({ ...tiny, vision: false }, { min_tier: "light", needs_vision: true }).selectable).toBe(false);
    expect(modelChoice({ ...tiny, tier: "light" }, REVERSE_ENGINEER.spec).selectable).toBe(false);
    expect(modelChoice({ ...tiny, unrated_choice: false }, QA.spec).selectable).toBe(false);
  });

  it("lets the owner choose any model only advice is against, with a plain warning", () => {
    const weak = { ...MODELS[0]!, warning_choice: true, reason: "this job needs a frontier model or better; this one is Light" };
    expect(modelChoice(weak, REVERSE_ENGINEER.spec)).toMatchObject({ selectable: true, warned: true, unrated: false });
    // No tool support: still selectable, the warning says what may not work, and a check stays on offer.
    const noTools = { ...MODELS[0]!, can_check_tools: true, warning_choice: true, reason: "backend wording" };
    expect(modelChoice(noTools, QA.spec)).toMatchObject({ selectable: true, warned: true, check: "unknown", reason: "The AI service doesn't say whether it can use tools, so it may not be able to use tools in work." });
    // Eligible for the backend, below the job's level here: a warning, not a refusal.
    expect(modelChoice(MODELS[1]!, { min_tier: "frontier", needs_vision: false }).warned).toBe(false);
    expect(modelChoice({ ...MODELS[1]!, tier: "light" }, REVERSE_ENGINEER.spec)).toMatchObject({ selectable: true, warned: true });
    // What cannot work (the backend gives no warning choice) stays off.
    expect(modelChoice({ ...weak, warning_choice: false }, REVERSE_ENGINEER.spec).selectable).toBe(false);
    // The request carries the owner's confirmation; a model that fits does not.
    const draft = (): HireDraft => ({ name: "", department_id: "d-eng", manager_id: null, model: { provider: "anthropic", model_id: "small", account_id: "acc-work" }, purpose: GOOD_PURPOSE });
    expect(buildHireRequest(draft(), QA, ORG, modelChoice(weak, QA.spec))?.accept_warnings).toBe(true);
    expect(buildHireRequest(draft(), QA, ORG, modelChoice(MODELS[1]!, QA.spec))?.accept_warnings).toBe(false);
    // Never chosen for the owner.
    expect(initialModel(modelChoices([weak], REVERSE_ENGINEER.spec), [weak.model_id])).toBeNull();
  });

  it("offers the tool check only where the backend allows it, and never makes such a model choosable", () => {
    const tiny = { ...MODELS[2]!, eligible: false, can_check_tools: true, reason: "backend wording" };
    const unknown = modelChoice(tiny, QA.spec);
    expect(unknown).toMatchObject({ selectable: false, check: "unknown", reason: "The AI service doesn't say whether it can use tools, and an employee needs that." });
    const failed = modelChoice({ ...tiny, tools_tested: { passed: false, at: "2026-12-20T12:00:00Z" } }, QA.spec);
    expect(failed).toMatchObject({ selectable: false, check: "failed" });
    expect(failed.reason).toContain("This AI can't do this work: tested on ");
    expect(modelChoice({ ...tiny, can_check_tools: false }, QA.spec)).toMatchObject({ selectable: false, check: null, reason: "backend wording" });
    // Passed, and still unrated: both are said.
    const passed = { ...tiny, can_check_tools: false, unrated_choice: true, tools_tested: { passed: true, at: "2026-12-20T12:00:00Z" } };
    expect(modelChoice(passed, QA.spec)).toMatchObject({ selectable: true, unrated: true, check: null });
  });

  it("says why a check told nothing, and whether a request was sent", () => {
    expect(notCheckedText({ status: "not_checked", why: "emergency_stop", detail: null, request_sent: false })).toBe("The emergency stop is on, so the AI was not asked. We still don't know whether it can use tools.");
    expect(notCheckedText({ status: "not_checked", why: "failed", detail: "timed out", request_sent: true })).toContain("One request was sent and may have cost money.");
  });

  it("says what a check costs before the click", () => {
    expect(checkCostText({ kind: "usd", at_most: 0.0021 })).toBe("This asks the AI once and costs at most $0.0021.");
    expect(checkCostText({ kind: "plan" })).toBe("This uses one request of your plan. No money is charged.");
    expect(checkCostText({ kind: "free" })).toBe("This asks the AI once. It costs nothing.");
    for (const unknown of [{ kind: "unknown" } as const, null, undefined]) expect(checkCostText(unknown)).toContain("the cost isn't known");
  });

  it("pre-chooses the only connected model, but never a refused one or one of several", () => {
    const tiny = { ...MODELS[2]!, eligible: false, unrated_choice: true };
    expect(initialModel(modelChoices([tiny], QA.spec), [])).toEqual({ provider: "ollama", model_id: "tiny", account_id: "acc-local" });
    expect(initialModel(modelChoices([MODELS[0]!], REVERSE_ENGINEER.spec), [])).toBeNull();
    expect(initialModel(modelChoices([tiny, MODELS[1]!], QA.spec), [])).toBeNull();
  });

  it("orders selectable models first and pre-chooses only a preferred selectable one", () => {
    const choices = modelChoices(MODELS, REVERSE_ENGINEER.spec);
    expect(choices.map((c) => c.model.model_id)).toEqual(["big", "tiny", "small"]);
    expect(initialModel(choices, [])).toBeNull();
    expect(initialModel(choices, ["small", "anthropic/big"])).toEqual({ provider: "anthropic", model_id: "big", account_id: "acc-work" });
  });
});

describe("org", () => {
  it("offers company-wide bosses plus the department's managers", () => {
    expect(managersFor(ORG, null).map((m) => m.id)).toEqual(["e-ceo"]);
    expect(managersFor(ORG, "d-eng").map((m) => m.id)).toEqual(["e-ceo", "e-eng"]);
  });
});

describe("stated purpose", () => {
  it("finds refused aims", () => {
    expect(refusedAim("Remove the DRM from it")).toBe("circumventing DRM");
    expect(refusedAim("Get past the License Check")).toBe("bypassing licence checks");
    expect(refusedAim("Write a compatible reader")).toBeNull();
  });

  it("needs a purpose, a 15-character statement, no refused aim and the rights confirmation", () => {
    expect(purposeProblems(EMPTY_PURPOSE)).toEqual([
      "Choose the purpose of the analysis.",
      "Describe the purpose in 15 to 2000 characters.",
      "Confirm that you have the right to analyse the files.",
    ]);
    expect(purposeProblems({ ...GOOD_PURPOSE, statement: "Write a keygen for the installer" })).toEqual(["Analysis for making key generators is not offered. If you mean something else, rephrase it."]);
    expect(purposeProblems(GOOD_PURPOSE)).toEqual([]);
  });
});

describe("hire", () => {
  const choices = modelChoices(MODELS, REVERSE_ENGINEER.spec);
  const draft = (over: Partial<HireDraft> = {}): HireDraft => ({ name: "", department_id: "d-eng", manager_id: null, model: { provider: "anthropic", model_id: "big", account_id: "acc-work" }, purpose: GOOD_PURPOSE, ...over });

  it("is ready with a selectable model and, for analysis jobs, a stated purpose", () => {
    expect(hireProblems(draft(), REVERSE_ENGINEER, choices, ORG)).toEqual([]);
    expect(hireProblems(draft({ purpose: EMPTY_PURPOSE }), REVERSE_ENGINEER, choices, ORG)).toHaveLength(3);
    expect(hireProblems(draft({ purpose: EMPTY_PURPOSE }), QA, modelChoices(MODELS, QA.spec), ORG)).toEqual([]);
  });

  it("refuses an ineligible or missing model, an unknown department and a manager from another department", () => {
    expect(hireProblems(draft({ model: null }), REVERSE_ENGINEER, choices, ORG)).toEqual(["Choose a model."]);
    expect(hireProblems(draft({ model: { provider: "anthropic", model_id: "small", account_id: "acc-work" } }), REVERSE_ENGINEER, choices, ORG)[0]).toContain("Small One is Light");
    expect(hireProblems(draft({ department_id: "d-x" }), REVERSE_ENGINEER, choices, ORG)).toContain("Choose a department of this company.");
    expect(hireProblems(draft({ manager_id: "e-res" }), REVERSE_ENGINEER, choices, ORG)).toEqual(["Choose a manager who can lead this department."]);
    expect(hireProblems(draft({ name: "x".repeat(81) }), REVERSE_ENGINEER, choices, ORG)).toEqual(["Keep the name to 80 characters."]);
  });

  it("builds the request with a trimmed name and the purpose only for analysis jobs", () => {
    const req = buildHireRequest(draft({ name: "  Rex " }), REVERSE_ENGINEER, ORG, null);
    expect(req).toEqual({
      profile_id: "builtin:reverse_engineer",
      profile_version: 1,
      company_id: "co-1",
      department_id: "d-eng",
      manager_id: null,
      name: "Rex",
      model: { provider: "anthropic", model_id: "big", account_id: "acc-work" },
      stated_purpose: { purpose: "interoperability", statement: GOOD_PURPOSE.statement, rights_confirmed: true },
      accept_unrated: false,
      accept_warnings: false,
    });
    expect(buildHireRequest(draft(), QA, ORG, null)?.stated_purpose).toBeNull();
    expect(buildHireRequest(draft(), QA, ORG, null)?.name).toBeNull();
    expect(buildHireRequest(draft({ model: null }), QA, ORG, null)).toBeNull();
    // It carries that the person accepted an unrated model, and only then.
    const unrated = modelChoice({ ...MODELS[2]!, eligible: false, unrated_choice: true }, QA.spec);
    expect(buildHireRequest(draft(), QA, ORG, unrated)?.accept_unrated).toBe(true);
    expect(buildHireRequest(draft(), QA, ORG, modelChoice(MODELS[1]!, QA.spec))?.accept_unrated).toBe(false);
  });

  it("words every outcome", () => {
    expect(outcomeText({ status: "hired", employee_id: "e", employee_name: "Rex", tools_withheld: ["re.analyze"] })).toEqual({ tone: "ok", title: "Rex was hired.", detail: "Withheld by company policy: Static reverse engineering (every re.* tool)." });
    expect(outcomeText({ status: "hired", employee_id: "e", employee_name: "Rex", tools_withheld: ["made.up"] }).detail).toBe("Withheld by company policy: made.up.");
    expect(outcomeText({ status: "use_existing", employee_id: "e", employee_name: "Rhea", reason: "free" }).tone).toBe("warn");
    expect(outcomeText({ status: "denied", reason: "no room" })).toMatchObject({ tone: "danger", detail: "no room" });
  });

  it("lists pending suggestions newest first", () => {
    const older = { ...SUGGESTION, id: "a", created_at: "2026-12-17T00:00:00Z" };
    const done = { ...SUGGESTION, id: "b", status: "accepted" as const };
    expect(pendingSuggestions([older, done, SUGGESTION]).map((s) => s.id)).toEqual(["sug-1", "a"]);
  });
});

describe("profile editor", () => {
  const valid = (): SpecDraft => specToDraft(RESEARCHER.spec);

  it("round-trips a spec through the draft", () => {
    const r = validateDraft(valid());
    expect(r.ok && r.spec).toEqual({ ...RESEARCHER.spec, tools: ["docs.write", "web.fetch", "web.search"] });
  });

  it("rejects unknown tools with the list of known ones", () => {
    const r = validateDraft({ ...valid(), tools: ["web.search", "shell.anything"] });
    expect(r.ok).toBe(false);
    if (!r.ok) {
      expect(r.errors.tools).toMatch(/^Unknown tool id\(s\): shell\.anything\. Known tool ids are: fs\.read, /);
      expect(r.errors.tools).toContain("re.analyze");
    }
  });

  it("accepts the built-in Reverse Engineer: it lists the re.analyze grant", () => {
    const r = validateDraft(specToDraft(REVERSE_ENGINEER.spec));
    expect(r.ok).toBe(true);
    expect(r.ok && r.spec.tools).toContain("re.analyze");
    expect(KNOWN_TOOLS.filter((t) => t.startsWith("re."))).toEqual(["re.analyze"]);
  });

  it("rejects the individual re.* tool ids: they are unlocked by the grant, not listed", () => {
    expect(RE_TOOL_IDS).toHaveLength(8);
    const r = validateDraft({ ...specToDraft(REVERSE_ENGINEER.spec), tools: ["fs.read", "re.identify"] });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.errors.tools).toMatch(/^Unknown tool id\(s\): re\.identify\./);
  });

  it("checks text, duties, skills and keywords like validate_spec", () => {
    const r = validateDraft({ ...emptyDraft(), skills: "Research: 7\n", keywords: "ab*" });
    expect(r.ok).toBe(false);
    if (!r.ok) {
      expect(r.errors).toMatchObject({
        title: "Title must not be empty.",
        summary: "Summary must not be empty.",
        duties: "A job needs at least one duty.",
        skills: 'Skill "Research" has level 7; levels range from 1 to 5.',
        instructions: "Working instructions must not be empty.",
        deliverable: "Report format must not be empty.",
        keywords: 'Keyword "ab*": a word ending in * needs at least 3 letters before it.',
      });
    }
    const dup = validateDraft({ ...valid(), skills: "Static analysis: 3\nstatic-analysis: 4" });
    expect(!dup.ok && dup.errors.skills).toBe('Skill "static-analysis" is listed more than once.');
    const noSkills = validateDraft({ ...valid(), skills: "" });
    expect(!noSkills.ok && noSkills.errors.skills).toBe("A job needs between 1 and 16 skills, got 0.");
  });

  it("parses skills as Name: level and explains a bad line", () => {
    expect(parseSkills("Binary analysis: 5\nC# - 3")).toEqual({ skills: [{ name: "Binary analysis", level: 5 }, { name: "C#", level: 3 }], error: null });
    expect(parseSkills("Just a name").error).toContain('write each skill as "Name: level"');
  });

  it("normalises keywords and drops duplicates", () => {
    const r = validateDraft({ ...valid(), keywords: "Reverse  Engineer*, reverse engineer*\nPCAP" });
    expect(r.ok && r.spec.keywords).toEqual(["reverse engineer*", "pcap"]);
  });

  it("finds a free clone title and spots taken titles", () => {
    expect(cloneTitle("Researcher", ["Researcher"])).toBe("Copy of Researcher");
    expect(cloneTitle("Researcher", ["Researcher", "copy of researcher"])).toBe("Copy of Researcher (2)");
    expect(titleTaken("  archive RESEARCHER ", PROFILES, null)).toBe(true);
    expect(titleTaken("Archive Researcher", PROFILES, "custom:1")).toBe(false);
  });
});

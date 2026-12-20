/** Test fixtures only. Never imported by the screens. */
import type { EligibleModel, HireApi, HireOrg, JobProfile, JobSpec, SuggestedHire } from "./types";

const spec = (over: Partial<JobSpec>): JobSpec => ({
  title: "Job",
  summary: "Does a job.",
  duties: ["Do the work"],
  skills: [{ name: "Work", level: 3 }],
  tools: ["fs.read"],
  approval_policy: "ask_for_high_risk",
  min_tier: "standard",
  needs_vision: false,
  instructions: "## How you work\nCarefully.",
  deliverable: "A Markdown report.",
  keywords: [],
  requires_authorisation: false,
  ...over,
});

export const RESEARCHER: JobProfile = {
  id: "builtin:researcher",
  origin: "built_in",
  cloned_from: null,
  version: 1,
  spec: spec({
    title: "Researcher",
    summary: "Finds, checks and summarises sources.",
    skills: [
      { name: "Research", level: 5 },
      { name: "Source evaluation", level: 4 },
    ],
    tools: ["web.search", "web.fetch", "docs.write"],
    min_tier: "strong",
    keywords: ["research*", "literature"],
  }),
};

export const REVERSE_ENGINEER: JobProfile = {
  id: "builtin:reverse_engineer",
  origin: "built_in",
  cloned_from: null,
  version: 1,
  spec: spec({
    title: "Reverse Engineer",
    summary: "Static analysis of binaries and file formats.",
    skills: [
      { name: "Reverse engineering", level: 5 },
      { name: "Disassembly", level: 4 },
    ],
    // As aai-jobs builtin/reverse_engineer.rs lists them.
    tools: ["code.search", "data.analyze", "docs.write", "fs.read", "message.send", "re.analyze", "security.scan"],
    approval_policy: "always_ask",
    min_tier: "frontier",
    instructions: "## How you work as a Reverse Engineer\nStatic analysis only.",
    deliverable: "1. Authorisation\n2. File identity",
    keywords: ["decompil*", "binary"],
    requires_authorisation: true,
  }),
};

export const QA: JobProfile = { id: "builtin:qa_tester", origin: "built_in", cloned_from: null, version: 1, spec: spec({ title: "QA Tester", tools: ["tests.run"] }) };

export const CUSTOM: JobProfile = {
  id: "custom:1",
  origin: "custom",
  cloned_from: "builtin:researcher",
  version: 3,
  spec: spec({ title: "Archive Researcher", summary: "Digs through archives.", tools: ["web.search"] }),
};

export const PROFILES: JobProfile[] = [QA, CUSTOM, REVERSE_ENGINEER, RESEARCHER];

export const ORG: HireOrg = {
  company_id: "co-1",
  company_name: "Acme",
  departments: [
    { id: "d-eng", name: "Engineering" },
    { id: "d-res", name: "Research" },
  ],
  managers: [
    { id: "e-ceo", name: "Ada", title: "CEO", department_id: null },
    { id: "e-eng", name: "Lin", title: "Head of Engineering", department_id: "d-eng" },
    { id: "e-res", name: "Rhea", title: "Head of Research", department_id: "d-res" },
  ],
};

const model = (over: Partial<EligibleModel>): EligibleModel => ({
  provider: "anthropic",
  model_id: "m",
  account_id: "acc-work",
  display_name: "M",
  source_label: "Anthropic, Work key",
  tier: "frontier",
  vision: true,
  local: false,
  eligible: true,
  unrated_choice: false,
  can_check_tools: false,
  tools_tested: null,
  reason: null,
  ...over,
});

export const MODELS: EligibleModel[] = [
  model({ model_id: "small", display_name: "Small One", tier: "light", eligible: false, reason: "A Reverse Engineer needs a Frontier model; Small One is Light." }),
  model({ model_id: "big", display_name: "Big One", tier: "frontier" }),
  model({ provider: "ollama", model_id: "tiny", display_name: "Tiny", tier: "unrated", local: true, account_id: "acc-local", source_label: "Ollama, This PC" }),
];

export const SUGGESTION: SuggestedHire = {
  id: "sug-1",
  source: "ceo",
  requested_by_name: "Ada (CEO)",
  reason: "The save-file work needs someone who can read the binary format.",
  task: { id: "t-9", title: "Document the save-file format" },
  created_at: "2026-12-18T10:00:00Z",
  status: "pending",
  proposal: {
    profile_id: "builtin:reverse_engineer",
    profile_title: "Reverse Engineer",
    profile_version: 1,
    company_id: "co-1",
    department_id: "d-eng",
    request: {
      company_id: "co-1",
      requested_by: "e-ceo",
      title: "Reverse Engineer",
      name: null,
      role_kind: "specialist",
      department_id: "d-eng",
      description: "",
      required_skills: [],
      responsibilities: [],
      tool_permissions: ["fs.read"],
      model_policy: {
        preferred_tier: 5,
        requires_tools: true,
        requires_vision: false,
        requires_long_context: false,
        preferred_models: [],
        max_cost_per_task_usd: null,
        allow_local_only: false,
      },
      justification: "",
    },
    min_tier: "frontier",
    needs_vision: false,
    approval_policy: "always_ask",
    requires_authorisation: true,
    tools_withheld: ["re.analyze"],
    policy_flags: [],
    requires_owner_approval: true,
  },
};

const never = <T>() => new Promise<T>(() => {});

/** An adapter that never answers: every screen must stay in its loading state. */
export const pendingApi: HireApi = {
  listProfiles: never,
  getProfile: never,
  createProfile: never,
  updateProfile: never,
  deleteProfile: never,
  listEligibleModels: never,
  checkTools: never,
  hire: never,
  listHireProposals: never,
  decideHireProposal: never,
};

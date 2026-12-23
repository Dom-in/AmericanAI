/**
 * MCP servers, skills and their grants (aai-mcp config.rs, policy.rs,
 * manager/*; aai-skills model.rs; aai-app extensions/). Same mirroring rules
 * as `api.ts`. Every text a server supplies (names of tools, descriptions,
 * hints) is untrusted and is shown as the server's claim.
 */
import type { SignInStatus } from "./api-mcp-sign-in";
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type Uuid } from "./api";

export type McpServerId = Uuid;
export type TrustLevel = "untrusted" | "standard" | "trusted";
export type RiskLevel = "low" | "medium" | "high" | "critical";
export type ToolApproval = "pending_review" | "approved" | "definition_changed";
export type WorkforceState = "not_approved" | "tool_list_changed" | "approved";

export interface McpServer {
  id: McpServerId;
  name: string;
  slug: string;
  transport: { type: "stdio" | "http"; [key: string]: unknown };
  enabled: boolean;
  trust: TrustLevel;
  /** The owner says it works on this PC only; otherwise its tools count as going online. */
  this_pc_only: boolean;
  created_at: IsoDateTime;
  last_connected_at: IsoDateTime | null;
  last_error: string | null;
  last_error_at: IsoDateTime | null;
}

export interface LaunchStatus {
  required: boolean;
  approved: boolean;
  spec_hash: string | null;
  command: string | null;
  working_dir: string | null;
  env_names: string[];
  approved_by: string | null;
  approved_at: IsoDateTime | null;
}

export interface ServerHints {
  read_only: boolean | null;
  destructive: boolean | null;
  idempotent: boolean | null;
  open_world: boolean | null;
}

export interface ToolPolicy {
  enabled: boolean;
  risk: RiskLevel;
  side_effect: string;
  requires_approval: boolean;
}

export interface McpTool {
  name: string;
  exposed_name: string;
  title: string | null;
  description: string;
  hints: ServerHints;
  policy: ToolPolicy;
  approval: ToolApproval;
  definition_hash: string;
  approved_description: string | null;
  present: boolean;
}

export interface WorkforceTool {
  name: string;
  exposed_name: string;
  title: string | null;
  description: string;
  hints: ServerHints;
  policy: ToolPolicy;
  usable: boolean;
  risk_override: RiskLevel | null;
}

export interface WorkforceServer {
  tool_list_hash: string;
  approval: { tool_list_hash: string; risk_overrides: Record<string, RiskLevel>; approved_by: string; approved_at: IsoDateTime } | null;
  state: WorkforceState;
  blockers: string[];
  tools: WorkforceTool[];
  launch_approved: boolean;
  remote: boolean;
}

export interface McpServerView {
  server: McpServer;
  target: string;
  launch: LaunchStatus;
  workforce: WorkforceServer;
  tools: McpTool[];
  registered_at_start: string[];
  restart_needed: boolean;
  permission: string;
  /** The browser sign-in, if there is one. */
  sign_in: SignInStatus | null;
  can_sign_in: boolean;
}

export interface ToolSyncReport {
  added: string[];
  changed: string[];
  removed: string[];
  rejected: unknown[];
}

export type NewServerInput = { kind: "local"; name: string; command: string; args: string[] } | { kind: "remote"; name: string; url: string };

export type PackageStatus = "fetched" | "scanned" | "pending_review" | "installed" | "disabled" | "update_available" | "quarantined" | "rejected";

export interface SkillPackage {
  id: string;
  name: string;
  publisher: string;
  active_version: string | null;
  enabled: boolean;
  first_party: boolean;
  status: PackageStatus;
  updated_at: IsoDateTime;
}

export interface SkillInfo {
  skill: { package_id: string; name: string };
  version: string;
  description: string;
  /** The SKILL.md `metadata` (untrusted for a package that is not built in). */
  metadata?: Record<string, string>;
  allowed_tools: string[];
  body_tokens: number;
}

/** `Scope` (adjacently tagged `kind`/`id`). */
export type SkillScope = { kind: "global" } | { kind: "company" | "department" | "employee"; id: string };

export interface SkillAssignment {
  skill: { package_id: string; name: string };
  scope: SkillScope;
  enabled: boolean;
  updated_at: IsoDateTime;
}

export type VersionState = "fetched" | "scanned" | "pending_review" | "approved" | "superseded" | "rejected" | "quarantined";

/** `Permissions` (aai-skills manifest.rs): a request, or what the owner granted. */
export interface SkillPermissions {
  tools: string[];
  network_hosts: string[];
  filesystem: { path: string; access: "read" | "write" }[];
  scripts: boolean;
}

export interface SkillPackageView {
  package: SkillPackage;
  skills: SkillInfo[];
  assignments: SkillAssignment[];
  other_versions: { version: string; state: VersionState; reason: string | null }[];
  granted: SkillPermissions;
}

export type FindingSeverity = "info" | "low" | "medium" | "high" | "critical";

export interface SkillFinding {
  severity: FindingSeverity;
  kind: string;
  file: string | null;
  line: number | null;
  message: string;
  /** The matching text from the package. Untrusted. */
  excerpt: string | null;
}

export interface SkillPackageDiff {
  from_version: string;
  to_version: string;
  downgrade: boolean;
  files_added: string[];
  files_removed: string[];
  files_changed: string[];
  skills_added: string[];
  skills_removed: string[];
  permissions_added: SkillPermissions;
  permissions_removed: SkillPermissions;
  summary: string;
}

export interface SkillPackageVersion {
  package_id: string;
  version: string;
  state: VersionState;
  manifest: { id: string; name: string; version: string; publisher: string; license: string; description: string; homepage?: string };
  inferred: boolean;
  origin: string;
  content_hash: string;
  files: { path: string; size: number; sha256: string }[];
  requested: SkillPermissions;
  granted: SkillPermissions | null;
  scan: { findings: SkillFinding[]; files_scanned: number; truncated: boolean; notice: string };
  diff: SkillPackageDiff | null;
  state_reason: string | null;
}

export type PublisherVerification = { status: "unverified"; reason: string } | { status: "verified"; publisher: string; public_key: string };

/** `Review` (aai-skills model.rs): everything needed to decide on one version. */
export interface SkillReview {
  package: SkillPackage;
  version: SkillPackageVersion;
  skills: SkillInfo[];
  publisher: PublisherVerification;
  serious_findings: number;
}

/** Where to assign a skill (aai-app `AssignScope`). */
export type AssignScope = { kind: "global" } | { kind: "company" | "department" | "employee"; id: string };

export interface ExtensionGrant {
  tool: string;
  /** `agent_apps`: the apps on this PC that work with the owner's own account. */
  kind: "mcp" | "skill" | "agent_apps";
  label: string;
  known: boolean;
  company_allows: boolean;
  employee_has: boolean | null;
}

/** The permission to change files, for every way of working. */
export const CHANGE_FILES = "fs.write";
/** aai-extagent `PERM_EXTERNAL_AGENT`: working through an app on this PC with the owner's account. */
export const AGENT_APPS = "external_agent.run";

export const extensionsApi = {
  mcpServers: () => call<McpServerView[]>("mcp_servers"),
  mcpAdd: (input: NewServerInput) => call<McpServerView>("mcp_server_add", { input }),
  mcpApproveLaunch: (id: McpServerId, specHash: string) => call<McpServerView>("mcp_approve_launch", { id, specHash }),
  mcpRefreshTools: (id: McpServerId) => call<ToolSyncReport>("mcp_refresh_tools", { id }),
  mcpSetTool: (id: McpServerId, tool: string, definitionHash: string | null, enable: boolean) => call<McpTool>("mcp_set_tool", { id, tool, definitionHash, enable }),
  mcpSetToolApproval: (id: McpServerId, tool: string, required: boolean) => call<McpTool>("mcp_set_tool_approval", { id, tool, required }),
  mcpUpdate: (id: McpServerId, trust: TrustLevel | null, enabled: boolean | null, thisPcOnly: boolean | null = null) => call<McpServerView>("mcp_update_server", { id, trust, enabled, thisPcOnly }),
  mcpRemove: (id: McpServerId) => call<null>("mcp_server_remove", { id }),
  mcpApproveForEmployees: (id: McpServerId, toolListHash: string, riskOverrides: Record<string, RiskLevel>) => call<McpServerView>("mcp_approve_for_employees", { id, toolListHash, riskOverrides }),
  mcpRevokeForEmployees: (id: McpServerId) => call<McpServerView>("mcp_revoke_for_employees", { id }),
  skillPackages: () => call<SkillPackageView[]>("skill_packages"),
  skillPackageSetEnabled: (packageId: string, enabled: boolean) => call<SkillPackage>("skill_package_set_enabled", { packageId, enabled }),
  skillReview: (packageId: string, version: string) => call<SkillReview>("skill_review", { packageId, version }),
  skillStage: (path: string) => call<SkillReview>("skill_stage", { path }),
  skillApprove: (packageId: string, version: string, contentHash: string, granted: SkillPermissions, acknowledgeFindings: boolean) =>
    call<SkillPackage>("skill_approve", { packageId, version, contentHash, granted, acknowledgeFindings }),
  skillReject: (packageId: string, version: string, reason: string) => call<null>("skill_reject", { packageId, version, reason }),
  skillUninstall: (packageId: string) => call<null>("skill_uninstall", { packageId }),
  skillAssign: (packageId: string, name: string, scope: AssignScope, enabled: boolean) => call<SkillAssignment[]>("skill_assign", { packageId, name, scope, enabled }),
  skillUnassign: (packageId: string, name: string, scope: AssignScope) => call<SkillAssignment[]>("skill_unassign", { packageId, name, scope }),
  grants: (companyId: CompanyId, employeeId: EmployeeId | null) => call<ExtensionGrant[]>("extension_grants", { companyId, employeeId }),
  /** `named`: the tools the screen said come into effect with it; the backend refuses if one is missing. */
  setGrant: (companyId: CompanyId, employeeId: EmployeeId | null, tool: string, granted: boolean, named: string[] = []) => call<null>("extension_grant_set", { companyId, employeeId, tool, granted, named }),
} as const;

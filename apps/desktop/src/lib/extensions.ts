/** Presentation of MCP servers, skills and grants. Pure, so it is unit tested. */
import type { FindingSeverity, McpServerView, PackageStatus, SkillInfo, SkillPermissions, SkillScope, ToolApproval, TrustLevel, VersionState } from "./api-extensions";
import { fixed } from "./format";
import { localizeTable, tr } from "./i18n";
import type { WorkTone as Tone } from "./work";

export const TRUST: Record<TrustLevel, { label: string; tone: Tone; help: string }> = {
  untrusted: { label: "Untrusted", tone: "danger", help: "Every call needs your approval; it cannot be approved for employees." },
  standard: { label: "Standard", tone: "warn", help: "Each tool's policy decides whether a call needs approval." },
  trusted: { label: "Trusted", tone: "ok", help: "As standard, with the server's longer descriptions and usage notes shown to models." },
};
localizeTable(TRUST, "extensions.trust", ["label", "help"]);

export const TOOL_APPROVAL: Record<ToolApproval, { label: string; tone: Tone }> = {
  pending_review: { label: "Not reviewed", tone: "neutral" },
  approved: { label: "Approved", tone: "ok" },
  definition_changed: { label: "Changed since approval", tone: "danger" },
};
localizeTable(TOOL_APPROVAL, "extensions.toolApproval", ["label"]);

export const PACKAGE_STATUS: Record<PackageStatus, { label: string; tone: Tone }> = {
  fetched: { label: "Fetched, not installed", tone: "neutral" },
  scanned: { label: "Scanned, not installed", tone: "neutral" },
  pending_review: { label: "Waiting for review", tone: "warn" },
  installed: { label: "Installed", tone: "ok" },
  disabled: { label: "Switched off", tone: "neutral" },
  update_available: { label: "Installed, update waiting", tone: "ok" },
  quarantined: { label: "Quarantined: files changed", tone: "danger" },
  rejected: { label: "Rejected", tone: "neutral" },
};
localizeTable(PACKAGE_STATUS, "extensions.packageStatus", ["label"]);

/** The next thing the owner has to do before employees can use the server, or `null` when nothing is left. */
export function nextStep(v: McpServerView): string | null {
  if (!v.server.enabled) return tr("extensions.nextStep.switchOn", "Switch the server on.");
  if (v.launch.required && !v.launch.approved) return tr("extensions.nextStep.approveLaunch", "Approve its launch command.");
  if (v.tools.length === 0) return tr("extensions.nextStep.connect", "Connect to read its tools.");
  if (!v.tools.some((t) => t.present && t.policy.enabled && t.approval === "approved")) return tr("extensions.nextStep.reviewTools", "Review and enable the tools employees may use.");
  if (v.server.trust === "untrusted") return tr("extensions.nextStep.raiseTrust", "Raise its trust to standard once you have checked it.");
  if (v.workforce.state !== "approved") return tr("extensions.nextStep.approveList", "Approve its tool list for employees.");
  if (v.restart_needed) return tr("extensions.nextStep.restart", "Restart AmericanAI: approved tools reach employees at the next start.");
  return null;
}

export function scopeLabel(scope: SkillScope, names: ReadonlyMap<string, string> = new Map()): string {
  if (scope.kind === "global") return tr("extensions.scope.global", "Everyone");
  const name = names.get(scope.id);
  const english = { company: "Company", department: "Department", employee: "Employee" }[scope.kind];
  const what = tr(`extensions.scope.${scope.kind}`, english);
  return name ? tr("extensions.scope.named", "{what}: {name}", { what, name }) : what;
}

/** Split a command line on spaces, keeping "quoted parts" together. */
export function splitArgs(line: string): string[] {
  const out: string[] = [];
  const re = /"([^"]*)"|(\S+)/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(line)) !== null) out.push(m[1] ?? m[2] ?? "");
  return out;
}

export const VERSION_STATE: Record<VersionState, { label: string; tone: Tone }> = {
  fetched: { label: "Fetched", tone: "neutral" },
  scanned: { label: "Scanned", tone: "neutral" },
  pending_review: { label: "Waiting for your review", tone: "warn" },
  approved: { label: "Approved", tone: "ok" },
  superseded: { label: "Kept for rollback", tone: "neutral" },
  rejected: { label: "Rejected", tone: "neutral" },
  quarantined: { label: "Quarantined", tone: "danger" },
};
localizeTable(VERSION_STATE, "extensions.versionState", ["label"]);

export const SEVERITY: Record<FindingSeverity, { label: string; tone: Tone }> = {
  info: { label: "Info", tone: "neutral" },
  low: { label: "Low", tone: "neutral" },
  medium: { label: "Medium", tone: "warn" },
  high: { label: "High", tone: "danger" },
  critical: { label: "Critical", tone: "danger" },
};
localizeTable(SEVERITY, "extensions.severity", ["label"]);

/** One thing a package asks for, as a checkbox on the review screen. */
export interface PermissionItem {
  key: string;
  label: string;
}

/** Every requested permission as a separate item, in a stable order. */
export function permissionItems(p: SkillPermissions): PermissionItem[] {
  return [
    ...p.tools.map((t) => ({ key: `tool:${t}`, label: tr("extensions.perm.tool", "Use the tool {name}", { name: t }) })),
    ...p.network_hosts.map((h) => ({ key: `host:${h}`, label: tr("extensions.perm.host", "Reach {host} over the network", { host: h }) })),
    ...p.filesystem.map((f) => ({
      key: `fs:${f.access}:${f.path}`,
      label: f.access === "write" ? tr("extensions.perm.write", "Write files in {path}", { path: f.path }) : tr("extensions.perm.read", "Read files in {path}", { path: f.path }),
    })),
    ...(p.scripts ? [{ key: "scripts", label: tr("extensions.perm.scripts", "Have its scripts run") }] : []),
  ];
}

/** The subset of `requested` whose items are in `chosen`: never more than was asked for. */
export function grantFrom(requested: SkillPermissions, chosen: ReadonlySet<string>): SkillPermissions {
  return {
    tools: requested.tools.filter((t) => chosen.has(`tool:${t}`)),
    network_hosts: requested.network_hosts.filter((h) => chosen.has(`host:${h}`)),
    filesystem: requested.filesystem.filter((f) => chosen.has(`fs:${f.access}:${f.path}`)),
    scripts: requested.scripts && chosen.has("scripts"),
  };
}

/** Whether a granted tool covers what a skill names: the same name, or a bare name covering its patterns (`Bash` covers `Bash(git:*)`). */
export function toolCovered(tool: string, granted: readonly string[]): boolean {
  if (granted.includes(tool)) return true;
  const bare = tool.split("(")[0] ?? tool;
  return bare !== tool && granted.includes(bare);
}

/** Skills that name a tool the grant does not cover; employees are refused such a skill entirely. */
export function skillsRefusedFor(skills: readonly SkillInfo[], grantedTools: readonly string[]): string[] {
  return skills.filter((s) => s.allowed_tools.some((t) => !toolCovered(t, grantedTools))).map((s) => s.skill.name);
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${fixed(n / 1024, 1)} KB`;
  return `${fixed(n / (1024 * 1024), 1)} MB`;
}

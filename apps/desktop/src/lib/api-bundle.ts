/**
 * Importing a company setup from a bundle file (aai-bundle plan.rs,
 * permissions.rs, import/apply.rs; src-tauri commands/bundle.rs). Same
 * mirroring rules as `api.ts`.
 *
 * Import is two steps: `bundle_preview` reads the file and returns a plan the
 * backend keeps; the screen adjusts it by `plan_id` and `bundle_apply` creates
 * the company. Everything imported starts paused, disabled or offline.
 */
import { call, type Uuid } from "./api";

/** `ItemKind`. */
export type BundleItemKind = "company" | "department" | "employee" | "skill" | "automation" | "mcp_server" | "document";

/** `PlannedAction` (serde tag "action", content "reason"). */
export type PlannedAction =
  | { action: "create" }
  | { action: "create_offline" }
  | { action: "assign_inactive" }
  | { action: "create_paused" }
  | { action: "create_unapproved" }
  | { action: "skip"; reason: string };

/** `PlanItem`. */
export interface BundlePlanItem {
  /** Bundle key; for skills `package/skill@scope`. */
  key: string;
  kind: BundleItemKind;
  label: string;
  action: PlannedAction;
}

/** `PermissionChange`: a setting looser than this installation's defaults. */
export interface PermissionChange {
  id: string;
  subject: string;
  subject_label: string;
  setting: string;
  requested: string;
  default: string;
  accepted: boolean;
}

/** `TextOrigin`: where a piece of text in the plan came from. */
export type TextOrigin = "bundle";

/**
 * `EmployeeInstructions`: an imported employee's standing instructions,
 * exactly as the bundle states them. Untrusted: show as plain text only.
 */
export interface EmployeeInstructions {
  key: string;
  name: string;
  title: string;
  origin: TextOrigin;
  description: string;
  responsibilities: string[];
  communication_style: string;
  traits: string[];
}

/** `ImportPlan` as serialised (the bundle itself and supplied values stay in the backend). */
export interface ImportPlan {
  company_name: string;
  items: BundlePlanItem[];
  permission_changes: PermissionChange[];
  /** Plain-language warnings from the backend, shown as written. */
  warnings: string[];
  employee_instructions: EmployeeInstructions[];
  /** The bundle carried an integrity digest, and it matched. */
  integrity_verified: boolean;
  /** Keys the owner left out. */
  excluded: string[];
}

/** `PlaceholderKind`: what kind of value a placeholder stands for. */
export type PlaceholderKind = "local_path" | "secret_reference" | "sensitive_value" | "value" | "url" | "external_id";

/** `Placeholder`. The description comes from the file: untrusted, plain text only. */
export interface Placeholder {
  key: string;
  kind: PlaceholderKind;
  description: string;
  required: boolean;
}

/** `InputRequest`: a value the owner must (or may) supply before importing. */
export interface InputRequest {
  placeholder: Placeholder;
  /** Key of the automation or MCP server that uses it. */
  used_by: string;
  /** A value has been supplied (the value itself stays in the backend). */
  filled: boolean;
}

/** src-tauri `PlanView`. */
export interface PlanView {
  plan_id: number;
  plan: ImportPlan;
  /** One per placeholder of an item still included. */
  inputs: InputRequest[];
  /** Required inputs without a value; Import is refused until this is empty. */
  missing_inputs: string[];
}

/** `ImportReport`. Maps are bundle key -> new id. */
export interface ImportReport {
  company_id: Uuid;
  departments: Record<string, Uuid>;
  employees: Record<string, Uuid>;
  automations: Record<string, Uuid>;
  mcp_servers: Record<string, Uuid>;
  documents: Record<string, Uuid>;
  skills_assigned: number;
  skipped: string[];
  applied_by: Uuid;
}

export const bundleApi = {
  /** Reads and checks the file; writes nothing. */
  preview: (json: string) => call<PlanView>("bundle_preview", { json }),
  /** Supplies the value of a placeholder. */
  setValue: (planId: number, key: string, value: string) => call<PlanView>("bundle_set_value", { planId, key, value }),
  /** Accepts one looser permission (signed-in person only; audited). There is no "accept all". */
  acceptPermission: (planId: number, changeId: string) => call<PlanView>("bundle_accept_permission", { planId, changeId }),
  /** Leaves out an automation, MCP server or document. */
  exclude: (planId: number, key: string) => call<PlanView>("bundle_exclude", { planId, key }),
  rename: (planId: number, name: string) => call<PlanView>("bundle_rename", { planId, name }),
  /** Creates the company. The plan is used up either way. */
  apply: (planId: number) => call<ImportReport>("bundle_apply", { planId }),
};

/**
 * Apps (integrations) from the Marketplace (aai-app extensions/apps). Same
 * mirroring rules as `api.ts`. Tool names and titles come from the server and
 * are untrusted; catalogue text comes from the curated list shipped with the app.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime } from "./api";
import type { LaunchStatus, McpServerId, ToolApproval, WorkforceState } from "./api-extensions";
import { queryKeys } from "./events";

/** Query key of the apps overview; under `extensions`, so MCP changes refresh it. */
export const APPS_QUERY_KEY = [...queryKeys.extensions, "apps"] as const;

export type AppProvenance = "official" | "community" | "unverified" | "builtin";
export type AppCategory = "productivity" | "documents" | "design" | "research" | "data" | "automation" | "coding" | "hosting" | "communication" | "customers" | "marketing" | "finance" | "other";
export type AppAccess = "read" | "write" | "destructive";
export type NeedKind = "api_token" | "bot_token" | "oauth" | "setting";
export type AppSupport = "supported" | "oauth_not_supported" | "builtin";

export interface AppNeed {
  id: string;
  kind: NeedKind;
  label: string;
  help_url: string | null;
  hint: string | null;
}

export type AppConnect =
  | { kind: "remote"; url: string; auth: { kind: "none" } | { kind: "bearer"; need: string } | { kind: "oauth" } }
  | { kind: "local"; runtime: "node" | "uv" | "docker" | "binary"; command: string; args: string[]; env: Record<string, string> }
  | { kind: "builtin"; settings_path: string };

export interface AppEntry {
  id: string;
  name: string;
  publisher: string;
  provenance: AppProvenance;
  category: AppCategory;
  featured: boolean;
  version: string;
  summary: string;
  /** `summary` in the app's other languages (aai-app catalogue.rs `summaries`); absent when there are none. */
  summaries?: Partial<Record<"pl" | "sv" | "de" | "es" | "fr" | "uk" | "pt-BR", string>>;
  description: string;
  website: string;
  privacy_url: string | null;
  source_url: string;
  docs_url: string | null;
  license: string;
  connect: AppConnect;
  needs: AppNeed[];
  capabilities: { group: string; access: AppAccess }[];
  example_prompts: string[];
  price_note: string;
  subscription_note: string | null;
}

export type AppScope = { kind: "company"; company_id: CompanyId } | { kind: "employee"; company_id: CompanyId; employee_id: EmployeeId };

export type ToolAccess = AppAccess | "unknown";

export interface AppTool {
  name: string;
  title: string | null;
  access: ToolAccess;
  access_source: "owner" | "server_claim" | "nobody";
  enabled: boolean;
  requires_approval: boolean;
  approval: ToolApproval;
}

export interface AppConnectionView {
  app_id: string;
  server_id: McpServerId;
  scope: AppScope;
  /** GitHub: the account whose token the tools use; null for a token of their own. */
  git_account: string | null;
  connected_at: IsoDateTime;
  server_present: boolean;
  launch: LaunchStatus | null;
  tools: AppTool[];
  added_write_tools: string[];
  needs_review: boolean;
  workforce: WorkforceState | null;
  open_to_employees: boolean;
  permission: string | null;
  last_error: string | null;
}

export interface AppCard {
  app: AppEntry;
  support: AppSupport;
  /** The app's account is connected (GitHub), with or without tools for employees. */
  signed_in: boolean;
  connection: AppConnectionView | null;
}

export interface AppsOverview {
  checked: string;
  apps: AppCard[];
}

/** `values`: need id -> what the owner typed. Sent once, never kept by the page. */
export interface ConnectAppInput {
  app_id: string;
  scope: AppScope;
  /** GitHub only: use this connected account; then `values` is empty. */
  git_account?: string;
  values: Record<string, string>;
}

export const appsApi = {
  list: () => call<AppsOverview>("apps_list"),
  connect: (input: ConnectAppInput) => call<AppConnectionView>("app_connect", { input }),
  test: (appId: string) => call<AppConnectionView>("app_test", { appId }),
  acceptTools: (appId: string) => call<AppConnectionView>("app_accept_tools", { appId }),
  disconnect: (appId: string) => call<null>("app_disconnect", { appId }),
};

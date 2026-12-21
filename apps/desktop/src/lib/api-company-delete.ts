/** Deleting a company (aai-app company_delete; src-tauri commands/companies.rs). Same mirroring rules as `api.ts`. */
import { call, type CompanyId, type IsoDateTime } from "./api";

/** `CompanyContents`: everything that goes, counted. */
export interface CompanyContents {
  employees: number;
  tasks: number;
  open_tasks: number;
  projects: number;
  goals: number;
  chats: number;
  automations: number;
  knowledge: number;
  /** Knowledge Base documents. */
  documents: number;
  /** Copies the app made of files picked for analysis. */
  analysis_copies: number;
  waiting: number;
}

/** `RecordedUse`: it stays. */
export interface RecordedUse {
  requests: number;
  input_tokens: number;
  output_tokens: number;
  known_cost_usd: number;
  unpriced_requests: number;
  app_launches: number;
  app_input_tokens: number;
  app_output_tokens: number;
  /** The agent app's own estimate, not a bill. */
  app_estimate_usd: number | null;
}

export type RunningKind = "task" | "chat_answer" | "automation" | "repository_action";

export interface RunningPiece {
  kind: RunningKind;
  title: string;
}

export interface KeptWorktree {
  branch: string;
  path: string;
  /** `null`: could not be read, so it may hold changes. */
  changed_files: number | null;
}

export interface CompanyDeletionPreview {
  name: string;
  contents: CompanyContents;
  recorded: RecordedUse;
  running: RunningPiece[];
  worktrees: KeptWorktree[];
  folder: string | null;
  connections_removed: string[];
  automations_switched_off: string[];
}

export type CompanyDeletion = { status: "deleted"; name: string; cleanup_pending: boolean } | { status: "still_running"; running: RunningPiece[] };

export interface DeletedCompany {
  id: CompanyId;
  name: string;
  deleted_at: IsoDateTime;
  recorded: RecordedUse;
  /** Id to name, for records that still name them. */
  employees: Record<string, string>;
}

export interface SavedSetup {
  name: string;
  /** What the file leaves out or changes, in the backend's words. */
  notes: string[];
}

export const companyDeleteApi = {
  preview: (id: CompanyId) => call<CompanyDeletionPreview>("company_delete_preview", { id }),
  /** Asks everything of the company to stop; returns what has not ended yet. */
  stop: (id: CompanyId) => call<RunningPiece[]>("company_delete_stop", { id }),
  /** For good. Audited; the backend checks the typed name and running work again. */
  remove: (id: CompanyId, typedName: string) => call<CompanyDeletion>("company_delete", { id, typedName }),
  deleted: () => call<DeletedCompany[]>("deleted_companies_list"),
  /** Opens the system save dialog; `null` when cancelled. */
  saveSetup: (companyId: CompanyId) => call<SavedSetup | null>("bundle_export_file", { companyId }),
};

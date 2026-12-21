/**
 * The file library (aai-app file_library.rs): files a company's employees made
 * or changed, and a read-only look at one text file. Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type RunId, type TaskId } from "./api";

/** `FileType`: from the file's extension only. */
export type FileType = "document" | "data" | "image" | "code" | "other";

/** `FileLibraryQuery`. */
export interface FileLibraryQuery {
  company: CompanyId;
  /** Every word must occur in the path. */
  search: string;
  file_type: FileType | null;
  employee: EmployeeId | null;
  task: TaskId | null;
  /** `FileLibraryPage.next` of the page before. */
  before: number | null;
}

/** `OnDisk`: serde `tag = "state"`. */
export type OnDisk =
  | { state: "present"; size: number; modified_at: IsoDateTime | null; full_path: string }
  | { state: "missing" }
  | { state: "unreadable"; reason: string };

/** `LibraryFile`. */
export interface LibraryFile {
  id: number;
  name: string;
  /** Relative to the company's folder. */
  path: string;
  file_type: FileType;
  /** The run made the file; otherwise it changed one that was there. */
  created: boolean;
  at: IsoDateTime;
  run_id: RunId;
  employee_id: EmployeeId;
  employee_name: string | null;
  task_id: TaskId | null;
  task_title: string | null;
  on_disk: OnDisk;
}

/** `FileLibraryPage`: newest first. */
export interface FileLibraryPage {
  files: LibraryFile[];
  next: number | null;
}

/** `FilePreview`: serde `tag = "state"`. */
export type FilePreview =
  | { state: "text"; text: string; truncated: boolean; size: number }
  | { state: "not_text"; size: number }
  | { state: "sensitive" }
  | { state: "missing" }
  | { state: "unreadable"; reason: string };

export const fileLibraryApi = {
  list: (query: FileLibraryQuery) => call<FileLibraryPage>("file_library_list", { query }),
  preview: (companyId: CompanyId, fileId: number) => call<FilePreview>("file_library_preview", { companyId, fileId }),
} as const;

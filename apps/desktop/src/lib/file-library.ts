/**
 * The Files screen's filters and labels. No JSX; unit tested in `file-library.test.ts`.
 * The filters live in the address, so "files of this task" is a link: /files?task=<id>.
 */
import type { FileLibraryQuery, FileType, LibraryFile } from "./api-file-library";

export const FILE_TYPES: readonly FileType[] = ["document", "data", "image", "code", "other"];

export interface FileFilters {
  search: string;
  type: FileType | "";
  employee: string;
  task: string;
}

export const NO_FILE_FILTERS: FileFilters = { search: "", type: "", employee: "", task: "" };

export function filtersFromParams(params: URLSearchParams): FileFilters {
  const type = params.get("type") ?? "";
  return {
    search: params.get("q") ?? "",
    type: (FILE_TYPES as readonly string[]).includes(type) ? (type as FileType) : "",
    employee: params.get("employee") ?? "",
    task: params.get("task") ?? "",
  };
}

export function paramsFromFilters(f: FileFilters): URLSearchParams {
  const params = new URLSearchParams();
  if (f.search.trim()) params.set("q", f.search);
  if (f.type) params.set("type", f.type);
  if (f.employee) params.set("employee", f.employee);
  if (f.task) params.set("task", f.task);
  return params;
}

export const isFiltered = (f: FileFilters): boolean => paramsFromFilters(f).toString() !== "";

export function fileQuery(company: string, f: FileFilters, before: number | null): FileLibraryQuery {
  return { company, search: f.search.trim(), file_type: f.type || null, employee: f.employee || null, task: f.task || null, before };
}

/** Where to see the work behind a file: its task, or the run when the task is gone or there was none. */
export function workLink(file: Pick<LibraryFile, "task_id" | "task_title" | "run_id">): { to: string; isTask: boolean } {
  const isTask = file.task_id !== null && file.task_title !== null;
  return { to: isTask ? `/tasks/${file.task_id}` : `/agents/${file.run_id}`, isTask };
}

/** The folder a file is in, "" for the company's own folder. */
export function folderOf(path: string): string {
  const at = path.lastIndexOf("/");
  return at < 0 ? "" : path.slice(0, at);
}

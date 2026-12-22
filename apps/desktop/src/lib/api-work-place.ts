/** Where an outside agent works on a task (src-tauri commands/work_place.rs). */
import { call } from "./api";
import type { HandoverView } from "./api-ext-agents";

export interface PlaceRepo {
  repository_id: string;
  name: string;
  downloaded: boolean;
  /** The owner has not let employees work in it: that comes first. */
  closed: boolean;
}

export type PlaceChoice = { kind: "own_folder" } | { kind: "repository"; repository_id: string };

/** The app's own folder with the task's files. */
export interface TaskFolder {
  path: string;
  state: { kind: "task" } | { kind: "kept" } | { kind: "apart"; files: string[] };
  /** Accepted, but not added to the project's folder: links that lead out of it, and names that are not allowed. */
  left_out: string[];
}

export interface TaskWorkPlace {
  /** The task waits for the owner to choose one of `repositories`, or to work without one. */
  choose: boolean;
  repositories: PlaceRepo[];
  /** The task waits for Git to be installed. */
  git_missing: boolean;
  folder: TaskFolder | null;
  /** The task waits for the owner to trust its repository. */
  trust: TrustAsk | null;
  /** A backup carries the task on while its agent app is at its usage limit. */
  handover: HandoverView | null;
}

/** The repository a task's AI app waits to be trusted for. */
export interface TrustAsk {
  company_id: string;
  repository_id: string;
  repository: string;
  app: string;
}

export const workPlaceApi = {
  get: (id: string) => call<TaskWorkPlace>("task_work_place", { id }),
  choose: (id: string, choice: PlaceChoice) => call<null>("task_work_place_choose", { id, choice }),
  openFolder: (id: string) => call<null>("task_folder_open", { id }),
  download: (repositoryId: string, folder: string) => call<unknown>("git_repository_download", { repositoryId, folder }),
};

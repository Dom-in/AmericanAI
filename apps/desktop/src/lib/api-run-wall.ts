/**
 * The live run wall (aai-app run_wall.rs; src-tauri commands/work.rs). One
 * tile per unfinished run, built from recorded rows only. Same mirroring
 * rules as `api.ts`.
 */
import { call, type IsoDateTime, type RunSummary } from "./api";
import type { ExecutionStatus } from "./api-rewind";

export interface WallCall {
  tool: string;
  /** The path, URL or command the call named, when its arguments name one. */
  target: string | null;
  status: ExecutionStatus;
  at: IsoDateTime;
}

export interface WallTile {
  run: RunSummary;
  /** `null` when the run has no company or the company no longer exists. */
  company_name: string | null;
  last_call: WallCall | null;
  /** Newest first, at most a dozen; `files_total` counts them all. */
  files_touched: string[];
  files_total: number;
  /** The approval the held call waits for. */
  approval_id: string | null;
}

/** Under "work": every run event refreshes the wall, so it never polls. */
export const RUN_WALL_KEY = ["work", "wall"] as const;

export const runWallApi = {
  tiles: () => call<WallTile[]>("run_wall"),
};

/** A run needs its owner: it holds a call for a decision. */
export const needsYou = (tile: Pick<WallTile, "run" | "approval_id">) => tile.run.status === "waiting_for_approval" || tile.approval_id !== null;

/** Up to this many tiles are all rendered; a longer wall renders only the rows near the screen. */
export const WALL_WINDOW_AFTER = 50;

/** The tiles in one row of a wall that is `columns` wide. */
export function tilesInRow<T>(tiles: readonly T[], row: number, columns: number): T[] {
  return tiles.slice(row * columns, (row + 1) * columns);
}

/** Keep at most two runs to compare; picking a third drops the oldest pick. */
export function toggleCompare(selected: readonly string[], id: string): string[] {
  if (selected.includes(id)) return selected.filter((s) => s !== id);
  return [...selected, id].slice(-2);
}

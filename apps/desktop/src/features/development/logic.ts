/** Decisions of the Development screens, without React. */
import type { CleanupPreview, DevWorkspace, UnsavedItem } from "@/lib/api-dev-workspaces";

/** Something is going on in it: an employee at work, or an action the owner started. */
export const isBusy = (w: DevWorkspace): boolean => w.working || w.running.length > 0;

/** What needs a look first: work going on, then requests that wait, then the newest (the order they come in). */
export function inOrder(list: readonly DevWorkspace[]): DevWorkspace[] {
  const rank = (w: DevWorkspace) => (isBusy(w) ? 0 : w.approvals_waiting > 0 ? 1 : 2);
  return [...list].sort((a, b) => rank(a) - rank(b));
}

/** How often to read again: work in progress changes files without telling the app. */
export const refreshEvery = (list: readonly DevWorkspace[] | undefined): number | false => (list?.some(isBusy) ? 10_000 : false);

export type DiffLineKind = "add" | "remove" | "place" | "same";

export interface DiffLine {
  kind: DiffLineKind;
  text: string;
}

/** A unified diff (or, with `isNew`, a whole new file) as lines. */
export function diffLines(text: string, isNew: boolean): DiffLine[] {
  const lines = text.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return lines.map((raw) => {
    const line = raw.replace(/\r$/, "");
    if (isNew) return { kind: "add", text: `+${line}` };
    const kind = line.startsWith("+") ? "add" : line.startsWith("-") ? "remove" : line.startsWith("@@") ? "place" : "same";
    return { kind, text: line };
  });
}

/** Unsaved files in two groups: work of the employee, and what git ignores (it can usually be made again). */
export function splitUnsaved(items: readonly UnsavedItem[]): { work: UnsavedItem[]; ignored: UnsavedItem[] } {
  return { work: items.filter((i) => !i.ignored), ignored: items.filter((i) => i.ignored) };
}

/** Whether the delete button works: the folder was read, nothing is in the way, and losing work was agreed to. */
export function mayCleanUp(preview: CleanupPreview | undefined, agreed: boolean): boolean {
  if (!preview || preview.blocked !== null) return false;
  return agreed || splitUnsaved(preview.unsaved).work.length === 0;
}

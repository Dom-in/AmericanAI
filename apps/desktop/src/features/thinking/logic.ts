/** Pure rules of the thinking control. */
import type { ThinkingLevel, ThinkingView } from "@/lib/api-thinking";

/** There is something to choose, or an old choice to tell about and clear. */
export function shows(v: ThinkingView): boolean {
  return v.levels.length > 0 || v.level !== null;
}

/** The current model's levels, plus a saved one it does not have (shown, not selectable). */
export function optionsOf(v: ThinkingView): { level: ThinkingLevel; available: boolean }[] {
  const options = v.levels.map((level) => ({ level, available: true }));
  return v.level && !v.levels.includes(v.level) ? [...options, { level: v.level, available: false }] : options;
}

export interface ThinkingNote {
  key: "noSetting" | "mapped" | "lastMapped" | "lastDropped";
  model: string | null;
  asked: ThinkingLevel;
  used: ThinkingLevel | null;
}

/** What the owner should know: the choice is not what the model gets, or was not last time. */
export function notesOf(v: ThinkingView): ThinkingNote[] {
  if (!v.level) return [];
  if (v.levels.length === 0) return [{ key: "noSetting", model: v.model, asked: v.level, used: null }];
  const notes: ThinkingNote[] = [];
  if (v.used && v.used !== v.level) notes.push({ key: "mapped", model: v.model, asked: v.level, used: v.used });
  const last = v.last_change;
  if (last) notes.push({ key: last.used ? "lastMapped" : "lastDropped", model: last.model_id, asked: last.asked, used: last.used });
  return notes;
}

import type { Task } from "@/lib/api";

type Extras = Pick<Task, "priority" | "category" | "deadline" | "spec">;

/** Does the task use any of the fields kept under "More options"? Then they start open when editing. */
export function hasExtras(task: Extras): boolean {
  return task.priority !== "normal" || task.category !== "other" || task.deadline !== null || task.spec.acceptance_criteria.length > 0 || task.spec.required_skills.length > 0;
}

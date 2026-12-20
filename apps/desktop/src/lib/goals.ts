/** Pure helpers for company goals: what is linked to each goal, and what one task is for. */
import type { CompanyGoals, Goal } from "./api-goals";

export interface GoalRow {
  goal: Goal;
  projectIds: string[];
  /** Tasks linked to the goal themselves (not through a project or parent task). */
  taskIds: string[];
  /** Every task working towards the goal, without cancelled ones. */
  total: number;
  done: number;
}

export function goalRows(g: CompanyGoals): GoalRow[] {
  return g.goals.map((goal) => {
    const tasks = g.tasks.filter((t) => t.goal_id === goal.id);
    const counted = tasks.filter((t) => !t.cancelled);
    return {
      goal,
      projectIds: g.projects.filter((p) => p.goal_id === goal.id).map((p) => p.project_id),
      taskIds: tasks.filter((t) => t.via === "task").map((t) => t.task_id),
      total: counted.length,
      done: counted.filter((t) => t.done).length,
    };
  });
}

export const isClosed = (goal: Goal) => goal.status === "reached" || goal.status === "dropped";

/** The goal a task works towards; nothing for a dropped goal, which is no reason to do it. */
export function goalOfTask(g: CompanyGoals | undefined, taskId: string): Goal | null {
  const id = g?.tasks.find((t) => t.task_id === taskId)?.goal_id;
  const goal = g?.goals.find((x) => x.id === id);
  return goal && goal.status !== "dropped" ? goal : null;
}

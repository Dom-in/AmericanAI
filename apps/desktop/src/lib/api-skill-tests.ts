/**
 * Saved test inputs for a skill (aai-skills trial.rs; aai-app
 * extensions/skill_tests.rs). Same mirroring rules as `api.ts`.
 */
import { call, type CompanyId, type EmployeeId, type IsoDateTime, type TaskId, type TaskStatus } from "./api";

export interface SkillTestInput {
  name: string;
  input: string;
  /** Text a good answer contains; compared without regard to case. */
  expects: string[];
}

export interface SkillTest extends SkillTestInput {
  id: string;
  skill: { package_id: string; name: string };
  created_at: IsoDateTime;
  updated_at: IsoDateTime;
}

export type TestVerdict = "good" | "bad";

export interface SkillTestRun {
  id: string;
  test_id: string;
  /** The version installed when the try was started. */
  version: string;
  task_id: TaskId;
  employee_id: EmployeeId;
  expects: string[];
  verdict: TestVerdict | null;
  created_at: IsoDateTime;
}

export interface SkillTestRunView {
  run: SkillTestRun;
  /** `null` when the task was deleted. */
  task_status: TaskStatus | null;
  answer: string | null;
  /** Empty until there is an answer. */
  checks: { text: string; found: boolean }[];
}

export interface SkillTestView {
  test: SkillTest;
  runs: SkillTestRunView[];
}

export interface SkillTester {
  employee_id: EmployeeId;
  name: string;
  company_id: CompanyId;
  company_name: string;
}

export interface SkillTestStarted {
  run: SkillTestRun;
  task_id: TaskId;
  not_started: string | null;
}

export const skillTestsApi = {
  list: (packageId: string, skill: string) => call<SkillTestView[]>("skill_tests", { packageId, skill }),
  testers: (packageId: string, skill: string) => call<SkillTester[]>("skill_testers", { packageId, skill }),
  save: (packageId: string, skill: string, id: string | null, input: SkillTestInput) => call<SkillTest>("skill_test_save", { packageId, skill, id, input }),
  remove: (id: string) => call<null>("skill_test_delete", { id }),
  start: (id: string, employeeId: EmployeeId) => call<SkillTestStarted>("skill_test_start", { id, employeeId }),
  judge: (runId: string, verdict: TestVerdict | null) => call<SkillTestRunView>("skill_test_judge", { runId, verdict }),
} as const;

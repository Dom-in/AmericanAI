/** The owner's go-ahead for analysis work on a task (aai-app jobs/analysis_files.rs; src-tauri commands/analysis.rs). */
import { call, type CompanyId, type IsoDateTime, type TaskId } from "@/lib/api";
import type { AnalysisPurpose, StatedPurpose } from "@/features/hire-from-profile/types";

export interface AnalysisAuthorisation {
  purpose: AnalysisPurpose;
  statement: string;
  /** Paths inside the company's folder. */
  files: string[];
  rights_confirmed: boolean;
  recorded_by: string;
  session_id: string;
  recorded_at: IsoDateTime;
}

export interface AnalysisGoAhead {
  /** The task's employee has a job that waits for it. */
  needed: boolean;
  /** Allowing files also switches on the employee's analysis tools. */
  switches_on_tools: boolean;
  authorisation: AnalysisAuthorisation | null;
}

/** A file picked in the system dialog; its path stays in the backend. */
export interface PickedFile {
  name: string;
  bytes: number;
}

export const analysisApi = {
  goAhead: (taskId: TaskId) => call<AnalysisGoAhead>("analysis_go_ahead", { taskId }),
  /** `null` when the person cancels the dialog. */
  pick: (taskId: TaskId) => call<PickedFile[] | null>("analysis_files_pick", { taskId }),
  allow: (companyId: CompanyId, taskId: TaskId, p: StatedPurpose) =>
    call<AnalysisAuthorisation>("analysis_files_allow", { companyId, taskId, purpose: p.purpose, statement: p.statement, rightsConfirmed: p.rights_confirmed }),
  withdraw: (companyId: CompanyId, taskId: TaskId) => call<boolean>("analysis_files_withdraw", { companyId, taskId }),
};

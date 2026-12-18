/**
 * Routes for areas that are live. Planned areas get their route from the
 * navigation registry (`nav.ts`) and render `PlannedPage`.
 */
import type { ReactElement } from "react";
import { AgentsPage, RunPage } from "@/features/agents/AgentsPage";
import { CompaniesPage } from "@/features/companies/CompaniesPage";
import { EmployeePage } from "@/features/organisation/EmployeePage";
import { DepartmentsPage, OrgPage } from "@/features/organisation/OrgPage";
import { PlanningPage } from "@/features/planning/PlanningPage";
import { PlanSessionPage } from "@/features/planning/PlanSessionPage";
import { ProjectPage } from "@/features/projects/ProjectPage";
import { ProjectsPage } from "@/features/projects/ProjectsPage";
import { ReviewsPage } from "@/features/reviews/ReviewsPage";
import { BoardPage } from "@/features/tasks/BoardPage";
import { TaskPage } from "@/features/tasks/TaskPage";
import { TasksPage } from "@/features/tasks/TasksPage";
import { AccountsPage } from "@/features/accounts/AccountsPage";
import { ActivityPage } from "@/features/activity/ActivityPage";
import { AuditPage } from "@/features/audit/AuditPage";
import { AnalyticsPage } from "@/features/analytics/AnalyticsPage";
import { HomePage } from "@/features/home/HomePage";
import { LocalPage } from "@/features/local/LocalPage";
import { ModelsPage } from "@/features/models/ModelsPage";
import { SettingsPage } from "@/features/settings/SettingsPage";
import { WorkspacePage } from "@/features/workspace/WorkspacePage";

export const LIVE_ROUTES: readonly { path: string; element: ReactElement }[] = [
  { path: "/", element: <HomePage /> },
  { path: "/workspace", element: <WorkspacePage /> },
  { path: "/workspace/:conversationId", element: <WorkspacePage /> },
  { path: "/companies", element: <CompaniesPage /> },
  { path: "/departments", element: <DepartmentsPage /> },
  { path: "/employees", element: <OrgPage /> },
  { path: "/employees/:employeeId", element: <EmployeePage /> },
  { path: "/tasks", element: <TasksPage /> },
  { path: "/tasks/:taskId", element: <TaskPage /> },
  { path: "/board", element: <BoardPage /> },
  { path: "/agents", element: <AgentsPage /> },
  { path: "/agents/:runId", element: <RunPage /> },
  { path: "/reviews", element: <ReviewsPage /> },
  { path: "/projects", element: <ProjectsPage /> },
  { path: "/projects/:projectId", element: <ProjectPage /> },
  { path: "/planning", element: <PlanningPage /> },
  { path: "/planning/:sessionId", element: <PlanSessionPage /> },
  { path: "/models", element: <ModelsPage /> },
  { path: "/accounts", element: <AccountsPage /> },
  { path: "/local", element: <LocalPage /> },
  { path: "/analytics", element: <AnalyticsPage /> },
  { path: "/activity", element: <ActivityPage /> },
  { path: "/audit", element: <AuditPage /> },
  { path: "/settings", element: <SettingsPage /> },
];

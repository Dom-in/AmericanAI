/**
 * Routes for areas that are live. Planned areas get their route from the
 * navigation registry (`nav.ts`) and render `PlannedPage`.
 *
 * Only the chat, which the app opens in, is in the startup bundle. Every other page is
 * its own chunk, loaded the first time it is opened (from disk, so it is quick).
 */
import { lazy, Suspense, type ComponentType, type ReactElement } from "react";
import { Navigate } from "react-router";
import { Skeleton } from "@/components/ui";
import { ChatPage } from "@/features/chat/ChatPage";

/** A page loaded on first visit. `pick` selects the named export from its module. */
function lazyPage<M>(load: () => Promise<M>, pick: (m: M) => ComponentType): ReactElement {
  const Page = lazy(() => load().then((m) => ({ default: pick(m) })));
  return (
    <Suspense
      fallback={
        <div className="page-scroll">
          <div className="page">
            <Skeleton lines={4} />
          </div>
        </div>
      }
    >
      <Page />
    </Suspense>
  );
}

const agents = () => import("@/features/agents/AgentsPage");
const org = () => import("@/features/organisation/OrgPage");
const marketplace = () => import("@/features/marketplace/MarketplacePage");
const communication = () => import("@/features/communication/CommunicationPage");
const workspace = () => import("@/features/workspace/WorkspacePage");

export const LIVE_ROUTES: readonly { path: string; element: ReactElement }[] = [
  // "/" is not a screen: App.tsx sends it to the chat, or to the setup on first launch.
  { path: "/home", element: lazyPage(() => import("@/features/home/HomePage"), (m) => m.HomePage) },
  { path: "/welcome", element: lazyPage(() => import("@/features/onboarding/OnboardingPage"), (m) => m.OnboardingPage) },
  // "Connect an AI" for an employee made without one.
  { path: "/connect-ai/:employeeId", element: lazyPage(() => import("@/features/first-run/ConnectAiPage"), (m) => m.ConnectAiPage) },
  // The messenger. `/chat/<employee id>` opens that conversation with the message box focused.
  { path: "/chat", element: <ChatPage /> },
  { path: "/chat/:employeeId", element: <ChatPage /> },
  { path: "/communication", element: lazyPage(communication, (m) => m.CommunicationPage) },
  { path: "/communication/:channelId", element: lazyPage(communication, (m) => m.CommunicationPage) },
  { path: "/workspace", element: lazyPage(workspace, (m) => m.WorkspacePage) },
  { path: "/workspace/:conversationId", element: lazyPage(workspace, (m) => m.WorkspacePage) },
  { path: "/assistant", element: lazyPage(() => import("@/features/assistant/AssistantPage"), (m) => m.AssistantPage) },
  { path: "/companies", element: lazyPage(() => import("@/features/companies/CompaniesPage"), (m) => m.CompaniesPage) },
  { path: "/companies/new", element: lazyPage(() => import("@/features/company-wizard/NewCompanyPage"), (m) => m.NewCompanyPage) },
  { path: "/departments", element: lazyPage(org, (m) => m.DepartmentsPage) },
  { path: "/employees", element: lazyPage(org, (m) => m.OrgPage) },
  { path: "/employees/:employeeId", element: lazyPage(() => import("@/features/organisation/EmployeePage"), (m) => m.EmployeePage) },
  { path: "/tasks", element: lazyPage(() => import("@/features/tasks/TasksPage"), (m) => m.TasksPage) },
  { path: "/tasks/:taskId", element: lazyPage(() => import("@/features/tasks/TaskPage"), (m) => m.TaskPage) },
  { path: "/board", element: lazyPage(() => import("@/features/tasks/BoardPage"), (m) => m.BoardPage) },
  { path: "/agents", element: lazyPage(agents, (m) => m.AgentsPage) },
  { path: "/agents/:runId", element: lazyPage(agents, (m) => m.RunPage) },
  { path: "/reviews", element: lazyPage(() => import("@/features/reviews/ReviewsPage"), (m) => m.ReviewsPage) },
  { path: "/questions", element: lazyPage(() => import("@/features/questions/QuestionsPage"), (m) => m.QuestionsPage) },
  { path: "/projects", element: lazyPage(() => import("@/features/projects/ProjectsPage"), (m) => m.ProjectsPage) },
  { path: "/projects/:projectId", element: lazyPage(() => import("@/features/projects/ProjectPage"), (m) => m.ProjectPage) },
  { path: "/results", element: lazyPage(() => import("@/features/outcomes/OutcomesPage"), (m) => m.OutcomesPage) },
  { path: "/planning", element: lazyPage(() => import("@/features/planning/PlanningPage"), (m) => m.PlanningPage) },
  { path: "/planning/:sessionId", element: lazyPage(() => import("@/features/planning/PlanSessionPage"), (m) => m.PlanSessionPage) },
  { path: "/workflows", element: lazyPage(() => import("@/features/automations/AutomationsPage"), (m) => m.AutomationsPage) },
  { path: "/models", element: lazyPage(() => import("@/features/models/ModelsPage"), (m) => m.ModelsPage) },
  { path: "/models/catalog", element: lazyPage(() => import("@/features/model-catalog/ModelCatalogPage"), (m) => m.ModelCatalogPage) },
  { path: "/connections", element: lazyPage(() => import("@/features/accounts/AccountsPage"), (m) => m.AccountsPage) },
  { path: "/accounts", element: <Navigate to="/connections" replace /> },
  { path: "/providers", element: lazyPage(() => import("@/features/provider-dashboard/ProviderDashboardPage"), (m) => m.ProviderDashboardPage) },
  { path: "/local", element: lazyPage(() => import("@/features/local/LocalPage"), (m) => m.LocalPage) },
  { path: "/external-agents", element: lazyPage(() => import("@/features/external-agents/ExternalAgentsPage"), (m) => m.ExternalAgentsPage) },
  { path: "/bridge", element: lazyPage(() => import("@/features/bridge/BridgePage"), (m) => m.BridgePage) },
  { path: "/mcp", element: lazyPage(() => import("@/features/extensions/McpPage"), (m) => m.McpPage) },
  { path: "/skills", element: lazyPage(() => import("@/features/extensions/SkillsPage"), (m) => m.SkillsPage) },
  { path: "/marketplace", element: lazyPage(marketplace, (m) => m.MarketplacePage) },
  { path: "/marketplace/:tab", element: lazyPage(marketplace, (m) => m.MarketplacePage) },
  { path: "/marketplace/:tab/:itemId", element: lazyPage(marketplace, (m) => m.MarketplacePage) },
  { path: "/analytics", element: lazyPage(() => import("@/features/analytics/AnalyticsPage"), (m) => m.AnalyticsPage) },
  { path: "/learned", element: lazyPage(() => import("@/features/learned/LearnedPage"), (m) => m.LearnedPage) },
  { path: "/reports", element: lazyPage(() => import("@/features/reports/ReportsPage"), (m) => m.ReportsPage) },
  { path: "/activity", element: lazyPage(() => import("@/features/activity/ActivityPage"), (m) => m.ActivityPage) },
  { path: "/resources", element: lazyPage(() => import("@/features/resources/ResourcesPage"), (m) => m.ResourcesPage) },
  { path: "/audit", element: lazyPage(() => import("@/features/audit/AuditPage"), (m) => m.AuditPage) },
  { path: "/settings", element: lazyPage(() => import("@/features/settings/SettingsPage"), (m) => m.SettingsPage) },
  { path: "/backups", element: lazyPage(() => import("@/features/backups/BackupsPage"), (m) => m.BackupsPage) },
  { path: "/budgets", element: lazyPage(() => import("@/features/budgets/BudgetsPage"), (m) => m.BudgetsPage) },
  { path: "/testing", element: lazyPage(() => import("@/features/testing/TestingPage"), (m) => m.TestingPage) },
  { path: "/knowledge", element: lazyPage(() => import("@/features/knowledge/KnowledgePage"), (m) => m.KnowledgePage) },
  { path: "/files", element: lazyPage(() => import("@/features/file-library/FileLibraryPage"), (m) => m.FileLibraryPage) },
  { path: "/undo", element: lazyPage(() => import("@/features/undo/UndoPage"), (m) => m.UndoPage) },
  { path: "/permissions", element: lazyPage(() => import("@/features/permissions/PermissionsPage"), (m) => m.PermissionsPage) },
  { path: "/checkup", element: lazyPage(() => import("@/features/checkup/CheckupPage"), (m) => m.CheckupPage) },
  { path: "/repositories", element: lazyPage(() => import("@/features/repositories/RepositoriesPage"), (m) => m.RepositoriesPage) },
  { path: "/repositories/guide", element: lazyPage(() => import("@/features/pull-request-guide/PullRequestGuidePage"), (m) => m.PullRequestGuidePage) },
  { path: "/development", element: lazyPage(() => import("@/features/development/DevelopmentPage"), (m) => m.DevelopmentPage) },
  { path: "/development/:workspaceId", element: lazyPage(() => import("@/features/development/WorkspaceDetailPage"), (m) => m.WorkspaceDetailPage) },
];

/**
 * Routes for areas that are live. Planned areas get their route from the
 * navigation registry (`nav.ts`) and render `PlannedPage`.
 */
import type { ReactElement } from "react";
import { AccountsPage } from "@/features/accounts/AccountsPage";
import { ActivityPage } from "@/features/activity/ActivityPage";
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
  { path: "/models", element: <ModelsPage /> },
  { path: "/accounts", element: <AccountsPage /> },
  { path: "/local", element: <LocalPage /> },
  { path: "/analytics", element: <AnalyticsPage /> },
  { path: "/activity", element: <ActivityPage /> },
  { path: "/settings", element: <SettingsPage /> },
];

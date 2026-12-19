/**
 * Links from a skill to the apps it needs. The Apps tab owns the real
 * answers (`features/marketplace/apps/links.ts`); until it lands these stubs
 * keep the same names and shapes, so switching is a one-line import change.
 *
 * The stub does not know which apps are connected, so it says "not
 * connected": the card then shows what the skill needs, which is true either way.
 */
import { marketplacePath } from "../registry";

/** Whether the app with this id is connected. Stub: unknown, treated as not connected. */
export function isAppConnected(_appId: string): boolean {
  return false;
}

/** Where the app's card in the Apps tab is. */
export function appCardLink(appId: string): string {
  return marketplacePath("apps", appId);
}

/** A readable name for an app id ("github" → "GitHub"). */
export function appName(appId: string): string {
  const known: Record<string, string> = { github: "GitHub", gitlab: "GitLab", trello: "Trello", telegram: "Telegram", slack: "Slack", discord: "Discord", notion: "Notion", jira: "Jira", linear: "Linear", gmail: "Gmail" };
  return known[appId] ?? appId.charAt(0).toUpperCase() + appId.slice(1);
}

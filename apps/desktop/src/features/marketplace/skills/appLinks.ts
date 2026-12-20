/**
 * Links from a skill to the apps it needs. The Apps tab owns the answers
 * (`features/marketplace/apps/links.ts`); this file re-exports them so the
 * Skills tab has one import, and adds a readable name for app ids that the
 * Apps catalogue does not list.
 */
export { appCardLink, isAppConnected, useAppConnected } from "../apps/links";

/** A readable name for an app id ("github" → "GitHub"). */
export function appName(appId: string): string {
  const known: Record<string, string> = { github: "GitHub", gitlab: "GitLab", trello: "Trello", telegram: "Telegram", slack: "Slack", discord: "Discord", notion: "Notion", jira: "Jira", linear: "Linear", gmail: "Gmail" };
  return known[appId] ?? appId.charAt(0).toUpperCase() + appId.slice(1);
}

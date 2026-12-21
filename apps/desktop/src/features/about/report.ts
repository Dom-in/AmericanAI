/**
 * "Report a problem": the address of our public bug form, with the version and Windows filled in
 * and nothing else. `reportUrl` takes only these two, so nothing else can get into the address.
 */
import type { SystemInfo } from "@/lib/api";
import { REPOSITORY } from "./links";

export interface ReportFacts {
  version: string;
  os: string;
}

/** `userAgentData` is in the WebView2 the app runs in, not yet in the TypeScript library. */
type UaData = { getHighEntropyValues?: (hints: string[]) => Promise<{ platform?: string; platformVersion?: string }> };

/** Microsoft's rule: platform version 13 and up is Windows 11, 1 to 12 is Windows 10. */
export function windowsName(platform: string | undefined, platformVersion: string | undefined): string {
  const major = Number.parseInt(platformVersion ?? "", 10);
  if (platform !== "Windows" || !(major > 0)) return "Windows";
  return major >= 13 ? "Windows 11" : "Windows 10";
}

export async function readWindowsName(nav: { userAgentData?: UaData } = navigator as { userAgentData?: UaData }): Promise<string> {
  try {
    const v = await nav.userAgentData?.getHighEntropyValues?.(["platformVersion"]);
    return windowsName(v?.platform, v?.platformVersion);
  } catch {
    return "Windows";
  }
}

/** What goes into the form. An unknown version stays empty: the person fills it in. */
export function reportFacts(system: Pick<SystemInfo, "app_version" | "debug_build" | "arch"> | undefined, windows: string): ReportFacts {
  return { version: system ? `${system.app_version}${system.debug_build ? " (development build)" : ""}` : "", os: system ? `${windows} (${system.arch})` : windows };
}

/** Field names are the ids in `.github/ISSUE_TEMPLATE/bug_report.yml`. */
export function reportUrl({ version, os }: ReportFacts): string {
  const query = new URLSearchParams({ template: "bug_report.yml" });
  if (version) query.set("version", version);
  if (os) query.set("os", os);
  return `${REPOSITORY}/issues/new?${query}`;
}

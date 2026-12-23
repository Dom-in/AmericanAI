import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import form from "../../../../../.github/ISSUE_TEMPLATE/bug_report.yml?raw";
import contacts from "../../../../../.github/ISSUE_TEMPLATE/config.yml?raw";
import type { SystemInfo } from "@/lib/api";
import { AboutPanel } from "./AboutPanel";
import { PRIVATE_SECURITY_REPORT_URL } from "./links";
import { ReportDialog } from "./ReportDialog";
import { readWindowsName, reportFacts, reportUrl, windowsName } from "./report";

/** Everything the app knows about this computer, to check that none of it leaves. */
const system: SystemInfo = {
  app_version: "0.1.3",
  tauri_version: "2.13.0",
  os: "windows",
  arch: "x86_64",
  data_dir: "C:\\Users\\Someone\\AppData\\RivoBot",
  log_dir: "C:\\Users\\Someone\\logs",
  database_path: "C:\\Users\\Someone\\aai.db",
  database_size_bytes: 4242,
  credential_store: "Windows Credential Manager",
  debug_build: false,
};
const render = (s: SystemInfo | undefined) =>
  renderToStaticMarkup(
    <QueryClientProvider client={new QueryClient()}>
      <ReportDialog system={s} onClose={() => {}} />
    </QueryClientProvider>,
  );

describe("the address of the report", () => {
  it("is exactly our bug form with the version and Windows", () => {
    expect(reportUrl(reportFacts(system, "Windows 11"))).toBe("https://github.com/Domin-Studio/RivoBot/issues/new?template=bug_report.yml&version=0.1.3&os=Windows+11+%28x86_64%29");
  });

  it("fills only fields the form has", () => {
    const params = [...new URL(reportUrl(reportFacts(system, "Windows 11"))).searchParams.keys()];
    expect(params).toEqual(["template", "version", "os"]);
    for (const id of params.slice(1)) expect(form).toMatch(new RegExp(`^ +id: ${id}\\s*$`, "m"));
  });

  it("leaves an unknown version for the person to fill in", () => {
    expect(reportUrl(reportFacts(undefined, "Windows"))).toBe("https://github.com/Domin-Studio/RivoBot/issues/new?template=bug_report.yml&os=Windows");
  });

  it("a value cannot add another field", () => {
    const url = new URL(reportUrl({ version: "1&logs=secret#x", os: "Windows" }));
    expect(url.searchParams.get("logs")).toBeNull();
    expect(url.searchParams.get("version")).toBe("1&logs=secret#x");
  });
});

describe("which Windows", () => {
  it("follows Microsoft's version table", () => {
    expect(windowsName("Windows", "19.0.0")).toBe("Windows 11");
    expect(windowsName("Windows", "13.0.0")).toBe("Windows 11");
    expect(windowsName("Windows", "10.0.0")).toBe("Windows 10");
    expect(windowsName("Windows", "0.3.0")).toBe("Windows");
    expect(windowsName(undefined, undefined)).toBe("Windows");
  });

  it("is just Windows when it cannot be read", async () => {
    expect(await readWindowsName({})).toBe("Windows");
    expect(await readWindowsName({ userAgentData: { getHighEntropyValues: () => Promise.reject(new Error("no")) } })).toBe("Windows");
    expect(await readWindowsName({ userAgentData: { getHighEntropyValues: async () => ({ platform: "Windows", platformVersion: "15.0.0" }) } })).toBe("Windows 11");
  });
});

describe("the dialog", () => {
  it("says it is public, what is filled in and that a GitHub account is needed, before anything opens", () => {
    const html = render(system);
    expect(html).toContain("The report is public");
    expect(html).toContain("0.1.3");
    expect(html).toContain("x86_64");
    expect(html).toContain("You need a GitHub account");
    expect(html).toContain("Copy the address");
  });

  it("shows and links nothing private", () => {
    expect(render(system)).not.toMatch(/Someone|AppData|4242|Credential/);
  });

  it("offers private reporting for security problems, at the address our forms use", () => {
    expect(contacts).toContain(`url: ${PRIVATE_SECURITY_REPORT_URL}`);
    expect(render(system)).toContain(`href="${PRIVATE_SECURITY_REPORT_URL}"`);
  });

  it("opens from a button in Settings > About, also while the version is unknown", () => {
    const html = renderToStaticMarkup(
      <QueryClientProvider client={new QueryClient()}>
        <AboutPanel system={undefined} />
      </QueryClientProvider>,
    );
    expect(html).toContain("Report a problem");
    expect(html).not.toContain("issues/new");
  });
});

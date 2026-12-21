import { afterEach, describe, expect, it, vi } from "vitest";
import { LIVE_ROUTES } from "@/app/routes";
import titleBar from "@/app/TitleBar.tsx?raw";
import accounts from "@/features/accounts/AccountsPage.tsx?raw";
import analytics from "@/features/analytics/AnalyticsPage.tsx?raw";
import automations from "@/features/automations/AutomationsPage.tsx?raw";
import caps from "@/features/budgets/CapsPanel.tsx?raw";
import chatPage from "@/features/chat/ChatPage.tsx?raw";
import employee from "@/features/organisation/EmployeePage.tsx?raw";
import org from "@/features/organisation/OrgPage.tsx?raw";
import { groupOf, SETTINGS_GROUPS } from "@/features/settings/groups";
import notifications from "@/features/settings/NotificationsPanel.tsx?raw";
import settings from "@/features/settings/SettingsPage.tsx?raw";
import tasks from "@/features/tasks/TasksPage.tsx?raw";
import { LOCALES, setLocale, t } from "@/lib/i18n";
import type { PaletteCommand } from "@/lib/palette";
import { HOW_TOS, findHowTos, howToCommands, withHowTos } from "./howto";
import source from "./howto.ts?raw";

const ids = (query: string) => findHowTos(query).map((h) => h.id);
const row = (title: string): PaletteCommand => ({ id: title, title, section: "x", run: () => {} });

afterEach(() => setLocale("en"));

describe("the answers", () => {
  it("are ten to twelve, and each opens a screen that exists", () => {
    expect(HOW_TOS.length).toBeGreaterThanOrEqual(10);
    expect(HOW_TOS.length).toBeLessThanOrEqual(12);
    const routes = LIVE_ROUTES.map((r) => r.path);
    for (const h of HOW_TOS) expect(routes, h.id).toContain(h.to.split("?")[0]);
  });

  it("open the right part of a screen that has parts", () => {
    const tabs = HOW_TOS.flatMap((h) => new URLSearchParams(h.to.split("?")[1]).get("tab") ?? []);
    expect(tabs).toEqual(["alerts", "look"]);
    for (const tab of tabs) expect(SETTINGS_GROUPS).toContain(tab);
    expect(groupOf("settings-sec-notify")).toBe("alerts");
    expect(groupOf("settings-sec-language")).toBe("look");
    expect(chatPage).toContain('params.get("people") === "1"');
  });

  it("name buttons that are on those screens", () => {
    for (const [screen, key] of [
      [org, "org.hire"],
      [tasks, "tasks.newTask"],
      [titleBar, "app.stop"],
      [analytics, "records.usage.cost"],
      [caps, "budgets.addCap"],
      [accounts, "accounts.addAccount"],
      [employee, "companies.chainPanelTitle"],
      [automations, "records.auto.new"],
      [automations, "records.auto.start.schedule"],
      [notifications, "notifySettings.enabled"],
      [settings, "settings.language"],
    ] as const) {
      expect(screen, key).toContain(`t("${key}")`);
      expect(source, key).toContain(`t("${key}")`);
    }
  });

  it("leave out what does not work for everyone in this version", () => {
    const all = howToCommands("how do I", () => {}).map((c) => `${c.title} ${c.hint}`).join(" ");
    expect(all).not.toMatch(/repositor|pull request|github|outside agent|delete/i);
  });

  it.each(LOCALES.map((l) => l.code))("are whole sentences in %s, found by a bare question", async (code) => {
    await setLocale(code);
    const all = howToCommands(t("howTo.opener"), () => {});
    expect(all).toHaveLength(HOW_TOS.length);
    for (const c of all) {
      expect(`${c.title} ${c.hint}`, c.id).not.toMatch(/[{}]|howTo\./);
      expect(c.hint, c.id).toMatch(/\.$/);
      expect(c.title, c.id).toMatch(/\?$/);
    }
    for (const h of HOW_TOS) expect(ids(t(`howTo.${h.id}.ask`)), `${code}: its own question finds ${h.id}`).toContain(h.id);
  });
});

describe("finding an answer", () => {
  it.each([
    ["how do I hire someone", "hire"],
    ["recruit", "hire"],
    ["give someone a task", "task"],
    ["stop everything", "stop"],
    ["how much does it cost?", "cost"],
    ["connect chatgpt account", "account"],
    ["mute sound", "notify"],
    ["old conversations", "oldChats"],
    ["change language", "language"],
  ])("%s", (query, id) => expect(ids(query)[0]).toBe(id));

  it.each([
    ["zatrudnić", "hire"],
    ["zatrudnic", "hire"],
    ["jak zatrudnić nowego pracownika", "hire"],
    ["zlecić zadanie", "task"],
    ["zatrzymać", "stop"],
    ["ile to kosztuje", "cost"],
    ["podłączyć konto", "account"],
    ["podlaczyc konto", "account"],
    ["wyłączyć dźwięk", "notify"],
    ["wylaczyc powiadomienia", "notify"],
    ["język", "language"],
    ["jezyk", "language"],
    ["stare rozmowy", "oldChats"],
  ])("in Polish: %s", async (query, id) => {
    await setLocale("pl");
    expect(ids(query)[0]).toBe(id);
  });

  it("finds nothing for nothing, or for words nobody listed", () => {
    for (const q of ["", "  ", "to", "xylophone", "how do I juggle"]) expect(ids(q), q).toEqual([]);
    expect(ids("?")).toHaveLength(HOW_TOS.length);
  });
});

describe("answers among the other results", () => {
  const found = [row("Hire someone"), row("Employees"), row("Hiring desk")];
  const answers = [row("How do I hire someone?")];

  it("a name that matches keeps the top, in its own order", () => {
    expect(withHowTos(found, answers, "hire").map((c) => c.id)).toEqual([...found, ...answers].map((c) => c.id));
    expect(withHowTos(found, answers, "Employees").slice(0, 3)).toEqual(found);
  });

  it("a question, or words that are no name, get the answers first", () => {
    expect(withHowTos(found, answers, "how do I hire")[0]).toBe(answers[0]);
    expect(withHowTos(found, answers, "recruit")[0]).toBe(answers[0]);
  });

  it("only opens the screen", () => {
    const go = vi.fn();
    howToCommands("recruit", go)[0]!.run();
    expect(go.mock.calls).toEqual([["/employees"]]);
    expect(source).not.toMatch(/invoke|call\(|api\./);
  });
});

/** Every refusal code has words in every language and one button to an existing place. */
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RefusalNotice, RefusalStep } from "@/components/Refusal";
import { ErrorState } from "@/components/ui";
import { failText } from "@/components/LoadProblem";
import { stepForCause } from "@/features/chat/replies";
import { AppError, toAppError } from "./api";
import { LOCALES, loadLocale, messagesOf, setLocale, t } from "./i18n";
import needs from "./refusal-codes.json";
import { PLACES, RELEASE_STOP, STEPS, askReleaseStop, fromBackend, onAskReleaseStop, refusedBy, stepFor, type RefusalCode } from "./refusals";

await Promise.all(LOCALES.map((l) => loadLocale(l.code)));
afterEach(() => void setLocale("en"));

const sources = import.meta.glob<string>("../**/*.tsx", { query: "?raw", import: "default", eager: true });

const TASK = "0198c0de-0000-7000-8000-000000000001";
const PERSON = "0198c0de-0000-7000-8000-000000000002";
const COMPANY = "0198c0de-0000-7000-8000-000000000003";
const about = { task: TASK, employee: PERSON, company: COMPANY };
const codes = Object.keys(needs) as RefusalCode[];

/** What the desktop backend sends (src-tauri error.rs): general code, key, facts and ids. */
const rejection = (code: string, message = "raw english words") =>
  toAppError({ code: "conflict", message: `conflict: ${message}`, provider_kind: null, retry_after_secs: null, key: `refusal.${code}`, params: Object.fromEntries((needs as Record<string, string[]>)[code]?.map((f) => [f, f === "count" || f === "limit" || f === "waiting" ? 3 : `«${f}»`]) ?? []), about });

const show = (node: React.ReactNode, at = "/elsewhere") => renderToStaticMarkup(<MemoryRouter initialEntries={[at]}>{node}</MemoryRouter>);

/** The place where each is put right. Release is a question, not a link. */
const LEADS: Record<RefusalCode, string | null> = {
  emergency_stop: null,
  company_stopped: "/employees?view=map",
  company_paused: "/companies#pauses",
  department_paused: "/companies#pauses",
  employee_paused: `/employees/${PERSON}`,
  task_closed: "/tasks",
  task_unassigned: `/tasks/${TASK}`,
  task_waits: `/tasks/${TASK}#task-parts`,
  task_unproven: `/tasks/${TASK}#task-conditions`,
  subtasks_open: `/tasks/${TASK}`,
  pull_request_open: `/tasks/${TASK}#task-pull-request`,
  employee_busy: `/tasks/${TASK}`,
  employee_full: `/employees/${PERSON}#wake-rules`,
  company_full: "/companies?edit=limits",
  review_queue_full: "/reviews",
  task_overlaps: `/tasks/${TASK}`,
  result_on_hold: "/results",
  result_needs_model: `/employees/${PERSON}`,
  no_boss: "/employees?hire=1",
  no_ai: "/connections",
  ai_unavailable: "/connections",
  ai_not_allowed: "/models",
  ai_key_refused: "/connections",
  ai_limit: "/connections",
  spending_limit: "/budgets",
  approval_waits: "/reviews",
  question_waits: "/questions",
  headcount_limit: "/companies?edit=limits",
  employee_left: "/employees",
};

describe("refusals", () => {
  it("has a step for exactly the codes the backend knows", () => {
    expect(Object.keys(STEPS).sort()).toEqual([...codes].sort());
  });

  it("has a reason and a next step in every language, with the facts the backend sends", () => {
    for (const l of LOCALES) {
      const table = messagesOf(l.code);
      for (const code of codes) {
        const words = ["why", "do"].map((part) => {
          const text = table.get(`refusals.${code}.${part}`);
          expect(typeof text, `${l.code} ${code}.${part}`).toBe("string");
          return text as string;
        });
        const used = [...new Set([...words.join(" ").matchAll(/\{(\w+)\}/g)].map((m) => m[1]!))].sort();
        expect(used, `${l.code} ${code}`).toEqual([...needs[code]].sort());
      }
      for (const place of Object.keys(PLACES)) expect(table.has(`refusals.go.${place}`), `${l.code} go.${place}`).toBe(true);
    }
  });

  it.each(codes)("%s: says why and what to do, and its button leads to the right place", async (code) => {
    const error = rejection(code);
    for (const locale of ["en", "pl"] as const) {
      await setLocale(locale);
      const html = show(<ErrorState error={error} />);
      expect(html).not.toContain("raw english words");
      expect(failText(error)).not.toMatch(/\{|raw english/);
      expect(html).toContain('aria-expanded="false"');
      const step = STEPS[code](about);
      expect(step.to).toBe(LEADS[code]);
      expect(html).toContain(t(step.label));
      if (LEADS[code]) expect(html).toContain(`href="${LEADS[code]}"`);
      else expect(html).toMatch(/<button type="button" class="btn btn-secondary btn-sm refusal-step"/);
    }
  });

  it("leads only to pages and parts that exist", () => {
    const routes = [...sources["../app/routes.tsx"]!.matchAll(/path: "([^"]+)"/g)].map((m) => new RegExp(`^${m[1]!.replace(/:\w+/g, "[^/]+")}$`));
    const all = Object.entries(sources).filter(([f]) => !f.includes(".test.")).map(([, s]) => s);
    const targets = [...Object.values(LEADS), ...Object.values(PLACES).map((p) => (p as (a: object) => string)(about))].filter((to) => to !== null);
    for (const to of targets) {
      const url = new URL(to, "http://x");
      expect(routes.some((r) => r.test(url.pathname)), to).toBe(true);
      if (url.hash) expect(all.some((s) => s.includes(`<Spot id="${url.hash.slice(1)}">`)), to).toBe(true);
      for (const [k, v] of url.searchParams) if (k !== "tab") expect(all.some((s) => s.includes(`params.get("${k}") === "${v}"`)), to).toBe(true);
    }
  });

  it("never puts text from the backend into an address", () => {
    const bad = fromBackend({ code: "employee_busy", message: "x", facts: { task: "T" }, about: { task: "../settings?x=1" } });
    expect(stepFor(bad)?.step.to).toBe("/tasks");
  });

  it("offers no button to the page the owner is already on, but does to a part of it", () => {
    expect(show(<RefusalStep error={rejection("task_unassigned")} />, `/tasks/${TASK}`)).toBe("");
    expect(show(<RefusalStep error={rejection("task_waits")} />, `/tasks/${TASK}`)).toContain("#task-parts");
  });

  it("keeps the raw text behind Details, without secrets", () => {
    const e = rejection("ai_key_refused", "401 for api_key=sk-abcdefgh12345678 at C:\\Users\\me\\x");
    expect(refusedBy(e)?.detail).not.toMatch(/sk-abc|Users/);
    const html = show(<RefusalNotice error={e} title="Held" />);
    expect(html).toContain("Details");
    expect(html).not.toContain("401");
  });

  it("asks before the stop is released: the button only opens the question", () => {
    const target = new EventTarget();
    vi.stubGlobal("window", target);
    const open = vi.fn();
    const off = onAskReleaseStop(open);
    askReleaseStop();
    expect(open).toHaveBeenCalledTimes(1);
    off();
    askReleaseStop();
    expect(open).toHaveBeenCalledTimes(1);
    vi.unstubAllGlobals();
    expect(sources["../app/AppShell.tsx"]).toContain("onAskReleaseStop(requestResume)");
  });

  it("falls back to the scrubbed text for a code this version does not know", () => {
    const e = new AppError({ code: "conflict", message: "conflict: something new", provider_kind: null, retry_after_secs: null, key: "refusal.brand_new" });
    expect(failText(e)).toBe("something new");
    expect(stepFor(e)).toBeNull();
  });

  it("gives a rejected key and a missing passphrase their place too", () => {
    expect(stepFor(toAppError({ code: "provider", message: "401", provider_kind: "auth", retry_after_secs: null }))?.step.to).toBe("/connections");
    expect(stepFor(toAppError({ code: "conflict", message: "x", provider_kind: null, retry_after_secs: null, key: "session.no_passphrase" }))?.step.to).toBe("/settings?tab=safety");
  });

  it("gives a held chat message the same places", () => {
    expect(stepForCause("emergency_stop", PERSON)).toBe(RELEASE_STOP);
    expect(stepForCause("company_limit", PERSON)?.to).toBe("/companies?edit=limits");
    expect(stepForCause("wakes_off", PERSON)?.to).toBe(`/employees/${PERSON}#wake-rules`);
    expect(stepForCause("app_closed", PERSON)).toBeNull();
  });
});

/**
 * Rendering tests. vitest runs in node without a DOM library, so these render
 * to static markup and inspect it; behaviour is covered by logic.test.ts.
 */
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it } from "vitest";
import { setLocale } from "@/lib/i18n";
import { HireDialog, HireFlow, type HireFlowProps } from "./HireDialog";
import { JobProfilesManager, ProfileEditor, ProfilesList } from "./JobProfilesManager";
import { orderProfiles, specToDraft } from "./logic";
import { SuggestedHiresList, SuggestedHiresPanel } from "./SuggestedHires";
import { MODELS, ORG, PROFILES, QA, RESEARCHER, REVERSE_ENGINEER, SUGGESTION, pendingApi } from "./fixtures.test-data";

const noop = () => {};
const ordered = orderProfiles(PROFILES);

function flow(over: Partial<HireFlowProps> = {}) {
  return renderToStaticMarkup(createElement(MemoryRouter, null, createElement(HireFlow, { api: pendingApi, org: ORG, profiles: ordered, onClose: noop, ...over })));
}

/** The opening tag of the button whose visible text is `label`. */
function buttonTag(html: string, label: string): string {
  const buttons = html.match(/<button[^>]*>(?:(?!<\/button>).)*<\/button>/gs) ?? [];
  const found = buttons.find((b) => b.replace(/<[^>]+>/g, "") === label);
  if (!found) throw new Error(`No button "${label}"`);
  return found.slice(0, found.indexOf(">") + 1);
}

describe("loading states", () => {
  it("shows only loading until the adapter answers", () => {
    const hire = renderToStaticMarkup(createElement(HireDialog, { api: pendingApi, org: ORG, open: true, onClose: noop }));
    expect(hire).toContain('aria-label="Loading"');
    expect(hire).not.toContain("hfp-card");
    const panel = renderToStaticMarkup(createElement(SuggestedHiresPanel, { api: pendingApi, org: ORG }));
    expect(panel).toContain('aria-label="Loading"');
    expect(panel).not.toContain("No suggested hires");
    const manager = renderToStaticMarkup(createElement(JobProfilesManager, { api: pendingApi }));
    expect(manager).toContain('aria-label="Loading"');
    expect(manager).not.toContain("<table");
  });

  it("renders nothing while closed", () => {
    expect(renderToStaticMarkup(createElement(HireDialog, { api: pendingApi, org: ORG, open: false, onClose: noop }))).toBe("");
  });
});

describe("HireFlow", () => {
  it("opens on the gallery with the Researcher first and its full preview", () => {
    const html = flow();
    const cards = html.match(/class="hfp-card-title">([^<]+)</g)?.map((m) => m.replace(/.*>/, "").replace("<", ""));
    expect(cards).toEqual(["Researcher", "Reverse Engineer", "QA Tester", "Archive Researcher"]);
    expect(html).toContain("Working instructions");
    expect(html).toContain("Finds, checks and summarises sources.");
    expect(html).toContain("Step 1 of 3");
  });

  it("shows the Reverse Engineer's rules prominently in its preview", () => {
    const html = flow({ initial: { profileId: REVERSE_ENGINEER.id, step: "profile" } });
    expect(html).toContain('aria-label="Reverse Engineer rules"');
    expect(html).toContain("Only files you have the right to analyse");
    expect(html).toContain("Static analysis only");
    expect(html).toContain("No DRM or licence-check bypass");
    // The rules come before the summary.
    expect(html.indexOf("hfp-rules")).toBeLessThan(html.indexOf("hfp-summary"));
  });

  it("leads on when no connected model can take the job, before and after the review", () => {
    const small = MODELS.filter((m) => m.model_id === "small");
    for (const step of ["details", "confirm"] as const) {
      const html = flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step }, initialModels: small });
      expect(html, step).toContain("None of your connected models can take this job yet.");
      expect(html, step).toContain('href="/models"');
      expect(html, step).toContain('href="/accounts?add=1"');
      expect(flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step }, initialModels: MODELS }), step).not.toContain('href="/models"');
    }
  });

  it("does not send the person away from a model they can have checked here", () => {
    const open = MODELS.filter((m) => m.model_id === "tiny").map((m) => ({ ...m, eligible: false, can_check_tools: true }));
    const html = flow({ initial: { profileId: RESEARCHER.id, departmentId: null, step: "details" }, initialModels: open });
    expect(html).toContain("hfp-tool-check");
    expect(html).not.toContain('href="/models"');
  });

  it("greys out what cannot be chosen with the reason, and offers models with a warning", () => {
    const html = flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step: "details" }, initialModels: MODELS });
    const input = (key: string) => html.match(new RegExp(`<input[^>]*value="${key}"[^>]*>`))?.[0] ?? "";
    expect(input("anthropic/small@acc-work")).toContain('disabled=""');
    expect(html).toContain("A Reverse Engineer needs a Frontier model; Small One is Light.");
    // Only advice is against it: the owner's choice, with the warning in plain words.
    expect(input("ollama/tiny@acc-local")).not.toContain("disabled");
    expect(html).toContain("May not work well:");
    expect(html).toContain("Tiny is not rated yet");
    expect(input("anthropic/big@acc-work")).not.toContain("disabled");
    expect(html).toContain("The department&#x27;s head");
  });

  it("offers an unrated model with one plain sentence when only the rating is missing", () => {
    const tiny = { ...MODELS[2]!, eligible: false, unrated_choice: true, reason: "backend wording" };
    const html = flow({ initial: { profileId: QA.id, departmentId: null, step: "details" }, initialModels: [tiny] });
    expect(html.match(/<input[^>]*value="ollama\/tiny@acc-local"[^>]*>/)?.[0]).not.toContain("disabled");
    expect(html).toContain("Not rated yet, so we can&#x27;t say how good it is for this job.");
    expect(html).not.toContain("Not available:");
    expect(html).not.toContain("backend wording");
  });

  it("says what a tool check does and costs before the click, and asks nothing by itself", () => {
    let asked = 0;
    const api = { ...pendingApi, checkTools: () => (asked++, new Promise<never>(() => {})) };
    const open = { ...MODELS[2]!, eligible: false, can_check_tools: true, check_cost: { kind: "usd" as const, at_most: 0.0021 } };
    const details = { profileId: QA.id, departmentId: null, step: "details" as const };
    const html = flow({ api, initial: details, initialModels: [open] });
    expect(buttonTag(html, "Check it now")).toContain("aria-describedby");
    expect(html).toContain("This asks the AI once and costs at most $0.0021.");
    const plan = flow({ api, initial: details, initialModels: [{ ...open, check_cost: { kind: "plan" as const } }] });
    expect(plan).toContain("This uses one request of your plan. No money is charged.");
    expect(html).not.toContain("Connect another AI");
    const failed = flow({ api, initial: details, initialModels: [{ ...open, tools_tested: { passed: false, at: "2026-12-20T12:00:00Z" } }] });
    expect(failed).toContain("This AI can&#x27;t do this work");
    expect(failed).toContain("Connect another AI under AI accounts");
    buttonTag(failed, "Check again");
    const passed = flow({ api, initial: details, initialModels: [{ ...open, can_check_tools: false, unrated_choice: true, tools_tested: { passed: true, at: "2026-12-20T12:00:00Z" } }] });
    expect(passed).toContain("Tool use: tested on ");
    expect(passed).not.toContain("Check it now");
    expect(asked).toBe(0);
  });

  it("asks for the purpose on confirmation of an analysis job", () => {
    const html = flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step: "confirm", preferredModels: ["big"] }, initialModels: MODELS });
    expect(html).toContain("State the purpose of this work");
    expect(html).toContain("I have the right to analyse the files");
    expect(html).toContain("Interoperability");
    expect(html).toContain("hfp-rules");
    // The preferred model is chosen in an effect, so the static render has none yet: the hire waits for it.
    expect(html).toContain("Choose a model.");
    expect(buttonTag(html, "Hire")).toContain("disabled");
  });

  it("does not ask for a purpose for other jobs", () => {
    const html = flow({ initial: { profileId: QA.id, departmentId: null, step: "confirm" }, initialModels: MODELS });
    expect(html).not.toContain("State the purpose");
    expect(html).not.toContain("hfp-rules");
  });

  it("labels the confirmation of a suggested hire as accepting it", () => {
    const html = flow({ initial: { profileId: RESEARCHER.id, departmentId: null, step: "confirm", suggestionId: "s" }, initialModels: MODELS });
    expect(html).toContain("Review suggested hire");
    expect(buttonTag(html, "Accept and hire")).toContain("disabled");
  });
});

describe("HireFlow accessibility", () => {
  it("profile cards are one radio group with a single Tab stop on the chosen card", () => {
    const html = flow();
    expect(html).toContain('role="radiogroup" aria-label="Job profiles"');
    expect(html).not.toContain('role="listbox"');
    const cards = html.match(/<button[^>]*class="hfp-card[^"]*"[^>]*>/g) ?? [];
    expect(cards).toHaveLength(4);
    for (const c of cards) expect(c).toContain('role="radio"');
    expect(cards.filter((c) => c.includes('tabindex="0"'))).toHaveLength(1);
    expect(cards[0]).toContain('aria-checked="true"');
    expect(cards[0]).toContain('tabindex="0"');
    expect(cards.slice(1).every((c) => c.includes('tabindex="-1"') && c.includes('aria-checked="false"'))).toBe(true);
  });

  it("each step has a heading to receive focus, and one primary button whose label follows the step", () => {
    const steps = [
      { html: flow(), heading: "Choose a job", action: "Continue" },
      { html: flow({ initial: { profileId: QA.id, departmentId: null, step: "details" }, initialModels: MODELS }), heading: "Name, place and model", action: "Review" },
      { html: flow({ initial: { profileId: QA.id, departmentId: null, step: "confirm" }, initialModels: MODELS }), heading: "Review and confirm", action: "Hire" },
    ];
    for (const s of steps) {
      expect(s.html).toContain(`<h3 class="hfp-step-title">${s.heading}</h3>`);
      const primaries = s.html.match(/<button[^>]*btn-primary[^>]*>/g) ?? [];
      expect(primaries).toHaveLength(1);
      expect(buttonTag(s.html, s.action)).toContain("btn-primary");
    }
  });

  it("links a disabled model's visible reason to its radio, with no tooltip", () => {
    const html = flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step: "details" }, initialModels: MODELS });
    const input = html.match(/<input[^>]*value="anthropic\/small@acc-work"[^>]*>/)?.[0] ?? "";
    const describedBy = input.match(/aria-describedby="([^"]+)"/)?.[1];
    expect(describedBy).toBeTruthy();
    expect(html).toContain(`id="${describedBy}"><span class="hfp-model-reason-label">Not available: </span>A Reverse Engineer needs a Frontier model; Small One is Light.`);
    expect(html).not.toMatch(/class="hfp-model[^"]*"[^>]*title=/);
  });

  it("the name field's hint is linked through Field", () => {
    const html = flow({ initial: { profileId: QA.id, departmentId: null, step: "details" }, initialModels: MODELS });
    const describedBy = html.match(/<input[^>]*aria-describedby="([^"]+)"[^>]*class="input"/)?.[1] ?? "";
    expect(describedBy).toMatch(/-hint$/);
    expect(html).toContain(`id="${describedBy}">Leave blank for a generated name.</p>`);
  });

  it("problem lists are static text tied to the Hire button, not alerts", () => {
    const html = flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step: "confirm" }, initialModels: MODELS });
    // Only the dialog's shared announcer is an alert region; the problem lists are not.
    expect(html.match(/role="alert"/g)).toHaveLength(1);
    expect(html).not.toMatch(/hfp-problems"[^>]*role="alert"/);
    const listId = html.match(/<ul class="hfp-problems" id="([^"]+)"/)?.[1];
    expect(listId).toBeTruthy();
    expect(buttonTag(html, "Hire")).toContain(`aria-describedby="${listId}"`);
  });
});

describe("SuggestedHiresList", () => {
  it("shows who asked, why, the task, and Accept / Edit / Reject", () => {
    const html = renderToStaticMarkup(createElement(SuggestedHiresList, { api: pendingApi, org: ORG, list: [SUGGESTION, { ...SUGGESTION, id: "x", status: "rejected" }], onDecided: noop }));
    expect(html.match(/hfp-suggestion"/g)).toHaveLength(1);
    expect(html).toContain("Hire a Reverse Engineer");
    expect(html).toContain("Ada (CEO)");
    expect(html).toContain("The save-file work needs someone who can read the binary format.");
    expect(html).toContain("Document the save-file format");
    expect(html).toContain("Company policy would withhold: re.analyze.");
    for (const label of ["Accept", "Edit", "Reject"]) expect(buttonTag(html, label)).not.toContain("disabled");
  });

  it("says so when nothing is pending", () => {
    const html = renderToStaticMarkup(createElement(SuggestedHiresList, { api: pendingApi, org: ORG, list: [], onDecided: noop }));
    expect(html).toContain("No suggested hires");
  });
});

describe("Job profiles manager", () => {
  it("offers Clone for built-ins and Edit / Clone / Delete for custom profiles", () => {
    const html = renderToStaticMarkup(createElement(ProfilesList, { api: pendingApi, profiles: ordered, onChanged: noop }));
    expect(html).toContain('aria-label="Clone Researcher"');
    expect(html).not.toContain('aria-label="Edit Researcher"');
    expect(html).not.toContain('aria-label="Delete Researcher"');
    expect(html).toContain('aria-label="Edit Archive Researcher"');
    expect(html).toContain('aria-label="Delete Archive Researcher"');
  });

  it("starts a clone with a free title", () => {
    const html = renderToStaticMarkup(createElement(ProfilesList, { api: pendingApi, profiles: ordered, onChanged: noop, initialEditor: { kind: "clone", source: RESEARCHER } }));
    expect(html).toContain('value="Copy of Researcher"');
    expect(html).toContain("Clone Researcher");
  });

  it("rejects an unknown tool with a message and blocks saving", () => {
    const html = renderToStaticMarkup(
      createElement(ProfileEditor, {
        api: pendingApi,
        mode: { kind: "edit", profile: RESEARCHER },
        profiles: ordered,
        onClose: noop,
        onSaved: noop,
        initialShowErrors: true,
        initialDraftOverride: { ...specToDraft(RESEARCHER.spec), tools: ["web.search", "shell.anything"] },
      }),
    );
    expect(html).toContain("Unknown tool id(s): shell.anything.");
    // The error is tied to the Tools group and the tool id input, and is not an alert.
    expect(html).toMatch(/<fieldset class="hfp-tools" aria-describedby="([^"]+)">[\s\S]*<p class="field-error" id="\1" aria-live="polite">Unknown tool id/);
    expect(html.match(/role="alert"/g)).toHaveLength(1); // the dialog's shared announcer only
    // Text fields get their hint linked through Field.
    expect(html).toMatch(/<textarea[^>]*aria-describedby="[^"]*-hint"/);
    // Tool names are visible text, not tooltips.
    expect(html).toContain("Search the web");
    expect(html).not.toMatch(/class="hfp-check"[^>]*title=/);
    expect(html).toContain("hfp-chip-bad");
    expect(html).toContain("Fix 1 problem before saving.");
    expect(buttonTag(html, "Save profile")).toContain("disabled");
  });
});

describe("hire from profile in Polish", () => {
  afterEach(() => setLocale("en"));

  it("shows the way to connect an AI when there is none, and says that it closes", () => {
    for (const step of ["details", "confirm"] as const) {
      const html = flow({ initial: { profileId: QA.id, departmentId: null, step }, initialModels: [] });
      expect(html, step).toContain('href="/accounts?add=1"');
      expect(html, step).toContain("this window closes and what you filled in is not kept");
    }
  });

  it("renders translated text with no missing keys", async () => {
    const render = () => [
      flow({ initial: { profileId: REVERSE_ENGINEER.id, step: "profile" } }),
      flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step: "details" }, initialModels: MODELS }),
      flow({ initial: { profileId: REVERSE_ENGINEER.id, departmentId: null, step: "confirm", preferredModels: ["big"] }, initialModels: MODELS }),
      renderToStaticMarkup(createElement(ProfilesList, { api: pendingApi, profiles: ordered, onChanged: noop, initialEditor: { kind: "clone", source: RESEARCHER } })),
      renderToStaticMarkup(createElement(SuggestedHiresList, { api: pendingApi, org: ORG, list: [SUGGESTION], onDecided: noop })),
    ];
    const en = render();
    await setLocale("pl");
    const pl = render();
    pl.forEach((html, i) => {
      expect(html).not.toBe(en[i]);
      expect(html).not.toMatch(/hireFromProfile\.\w/);
    });
    expect(pl[0]).toContain("Zatrudnij z profilu stanowiska");
  });
});
